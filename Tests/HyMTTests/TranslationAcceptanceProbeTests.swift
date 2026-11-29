import XCTest
@testable import HyMT

final class TranslationAcceptanceProbeTests: XCTestCase {
    private var configuration: IOSTranslationConfiguration {
        IOSTranslationConfiguration(provider: .custom, baseURL: "http://127.0.0.1:54321/primary/v1", model: "unit-model",
            apiKey: "unit-primary-secret", targetCode: "en", interfaceLanguage: .uk, style: .auto, tone: .standard)
    }

    private var service: TranslationService {
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [AcceptanceURLProtocol.self]
        return TranslationService(session: URLSession(configuration: session))
    }

    func testEachConfiguredProviderIsCheckedOnceAndPrivateConfigurationIsAbsentFromReport() async throws {
        var config = configuration
        config.fallback = config.backend
        config.fallback?.baseURL = "http://127.0.0.1:54321/backup/v1"
        config.fallback?.apiKey = "unit-backup-secret"
        config.fallbackProviderTitle = "Backup"
        AcceptanceURLProtocol.reset()
        let result = await TranslationAcceptanceProbe.run(configuration: config, service: service)
        XCTAssertFalse(result.passed)
        XCTAssertEqual(result.checks.count, 2)
        XCTAssertEqual(result.checks[0].error, "rateLimited")
        XCTAssertTrue(result.checks[1].passed)
        XCTAssertEqual(AcceptanceURLProtocol.paths, ["/primary/v1/chat/completions", "/backup/v1/chat/completions"])
        let report = String(decoding: try JSONEncoder().encode(result), as: UTF8.self)
        for value in ["unit-primary-secret", "unit-backup-secret", "127.0.0.1", "unit-model"] {
            XCTAssertFalse(report.contains(value), value)
        }
    }

    func testQuotaFailureDoesNotRetryAndReflectedCredentialsAreRedacted() async throws {
        AcceptanceURLProtocol.reset()
        let limited = await TranslationAcceptanceProbe.run(configuration: configuration, service: service)
        XCTAssertFalse(limited.passed)
        XCTAssertEqual(AcceptanceURLProtocol.paths.count, 1)
        var config = configuration
        config.baseURL = "http://127.0.0.1:54321/redaction/v1"
        let reflected = await TranslationAcceptanceProbe.run(configuration: config, service: service)
        XCTAssertTrue(reflected.passed)
        let report = String(decoding: try JSONEncoder().encode(reflected), as: UTF8.self)
        XCTAssertFalse(report.contains("unit-primary-secret"))
        XCTAssertTrue(report.contains("[redacted]"))
    }
}

private final class AcceptanceURLProtocol: URLProtocol {
    private static let lock = NSLock()
    private static var requests: [String] = []
    static var paths: [String] { lock.lock(); defer { lock.unlock() }; return requests }
    static func reset() { lock.lock(); defer { lock.unlock() }; requests = [] }
    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "127.0.0.1" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let url = request.url!
        Self.lock.lock(); Self.requests.append(url.path); Self.lock.unlock()
        let status = url.path.hasPrefix("/primary/") ? 429 : 200
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "text/event-stream"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        if status == 200 {
            let reflected = url.path.hasPrefix("/redaction/") ? " unit-primary-secret" : ""
            let runs = [["id": 0, "text": "Річковий "], ["id": 1, "text": "берег" + reflected],
                        ["id": 2, "text": " поруч зі старим мостом. Модель: openai/gpt-4o."]]
            let content = String(decoding: try! JSONSerialization.data(withJSONObject: runs), as: UTF8.self)
            let event = try! JSONSerialization.data(withJSONObject: ["choices": [["delta": ["content": content]]]])
            let body = "data: \(String(decoding: event, as: UTF8.self))\n\ndata: [DONE]\n\n"
            client?.urlProtocol(self, didLoad: Data(body.utf8))
        }
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}
