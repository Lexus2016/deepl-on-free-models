import XCTest
@testable import DeepL_oFM

final class SafariRequestsTests: XCTestCase {
    override func tearDown() { StubProvider.reset(); super.tearDown() }

    private func configuration(_ baseURL: String, key: String = "", model: String = "m",
                               fallback: String? = nil) -> IOSTranslationConfiguration {
        var value = IOSTranslationConfiguration(provider: .custom, baseURL: baseURL, model: model, apiKey: key,
            targetCode: "uk", interfaceLanguage: .de, style: .auto, tone: .standard, preferLocalTranslation: false)
        if let fallback {
            var backup = value.backend
            backup.baseURL = fallback
            value.fallback = backup
        }
        return value
    }

    private var stubbedService: TranslationService {
        let session = SafariRequests.sessionConfiguration
        session.protocolClasses = [StubProvider.self]
        return TranslationService(session: URLSession(configuration: session))
    }

    func testOneServiceIsSharedWithoutStoringAccountData() {
        XCTAssertTrue(SafariRequests.service === SafariRequests.service)
        let session = SafariRequests.sessionConfiguration
        XCTAssertNil(session.httpCookieStorage)
        XCTAssertNil(session.urlCredentialStorage)
        XCTAssertNil(session.urlCache)
        XCTAssertEqual(session.timeoutIntervalForResource, 120)
    }

    func testSharedServiceUsesTheKeySavedMostRecently() async {
        let service = stubbedService
        let message: [String: Any] = ["operation": "translate", "text": "Download", "target": "uk"]
        for key in ["first", "second"] {
            let current = configuration("https://provider.test/v1", key: key)
            let reply = await SafariRequests.reply(to: message, loadConfiguration: { current }, service: service)
            XCTAssertEqual(reply["text"] as? String, "Завантажити")
        }
        XCTAssertEqual(StubProvider.authorizations, ["Bearer first", "Bearer second"])
    }

    func testLocalModelsGetMoreTimeAndThePageWaitsLongest() async {
        let cloud = "https://provider.test/v1", lan = "http://192.168.1.5:11434/v1"
        XCTAssertEqual(SafariRequests.budget(for: configuration(cloud)), 35)
        XCTAssertEqual(SafariRequests.budget(for: configuration(lan)), 125)
        XCTAssertEqual(SafariRequests.budget(for: configuration(cloud, fallback: "https://backup.test/v1")), 95)
        XCTAssertEqual(SafariRequests.budget(for: configuration(lan, fallback: cloud)), 155)
        let local = configuration(lan)
        let status = await SafariRequests.reply(to: ["operation": "status"], loadConfiguration: { local })
        XCTAssertEqual(status["timeout"] as? Int, 130)
        XCTAssertEqual(status["language"] as? String, "de")
    }

    func testRunningOutOfTimeIsReportedAsATimeout() async {
        StubProvider.setSilent()
        let local = configuration("http://127.0.0.1:11434/v1")
        let started = Date()
        let reply = await SafariRequests.reply(to: ["operation": "translate", "text": "Download", "target": "uk"],
            loadConfiguration: { local }, service: stubbedService, limit: .milliseconds(200))
        XCTAssertEqual(reply["error"] as? String, "timeout")
        XCTAssertLessThan(Date().timeIntervalSince(started), 5)
    }

    func testSourceMarkChangesWithTheModelAndHidesSettings() {
        let first = configuration("https://provider.test/v1", key: "secret")
        let mark = SafariRequests.source(for: first)
        XCTAssertEqual(mark, SafariRequests.source(for: first))
        XCTAssertNotEqual(mark, SafariRequests.source(for: configuration("https://provider.test/v1", key: "secret", model: "other")))
        XCTAssertEqual(mark.count, 16)
        XCTAssertFalse(mark.contains("provider") || mark.contains("secret"))
    }
}

final class StubProvider: URLProtocol {
    private static let lock = NSLock()
    private static var headers: [String] = []
    private static var silent = false

    static var authorizations: [String] { lock.withLock { headers } }
    static func setSilent() { lock.withLock { silent = true } }
    static func reset() { lock.withLock { headers = []; silent = false } }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let isSilent = Self.lock.withLock {
            Self.headers.append(request.value(forHTTPHeaderField: "Authorization") ?? "")
            return Self.silent
        }
        if isSilent { return }
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Завантажити\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}
