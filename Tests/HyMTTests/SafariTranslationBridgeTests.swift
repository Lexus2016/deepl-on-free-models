import Foundation
import XCTest
@testable import HyMT

final class SafariTranslationBridgeTests: XCTestCase {
    func testTechnicalAndNumericCellsPreserveRunsWithoutAnyProviderRequest() async {
        let configuration = configuration
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: TranslationService(session: URLSession(configuration: session)))
        SafariTranslationURLProtocol.resetRequests()
        let runs = [" openai/", "gpt-4o", " ($0.25) "]
        let result = await bridge.handle(["operation": "translate", "text": runs.joined(), "runs": runs,
                                          "target": "uk", "useFallback": true, "fallbackRequests": 19])
        XCTAssertEqual(result["runs"] as? [String], runs)
        XCTAssertEqual(result["preserved"] as? Bool, true)
        XCTAssertEqual(result["usingFallback"] as? Bool, true)
        XCTAssertEqual(result["fallbackRequests"] as? Int, 19)
        let number = await bridge.handle(["operation": "translate", "text": "$123.45", "target": "uk"])
        XCTAssertEqual(number["text"] as? String, "$123.45")
        for count in [-1, 21] {
            let invalid = await bridge.handle(["operation": "translate", "text": "openai/gpt-4o", "target": "uk", "fallbackRequests": count])
            XCTAssertEqual(invalid["error"] as? String, "request")
            XCTAssertNil(invalid["preserved"])
        }
        XCTAssertTrue(SafariTranslationURLProtocol.recordedPaths.isEmpty)
    }

    private var configuration: IOSTranslationConfiguration {
        IOSTranslationConfiguration(
            provider: .custom, baseURL: "http://127.0.0.1:54321/v1", model: "test",
            apiKey: "unit-test-not-a-real-key", targetCode: "uk", interfaceLanguage: .uk,
            style: .auto, tone: .standard
        )
    }

    func testStatusReturnsOnlyPublicProviderAndLanguageInformation() async throws {
        let bridge = SafariTranslationBridge(loadConfiguration: { self.configuration })
        let result = await bridge.handle(["operation": "status"])
        XCTAssertEqual(result["target"] as? String, "uk")
        XCTAssertEqual(result["ready"] as? Bool, true)
        XCTAssertFalse(try String(decoding: JSONSerialization.data(withJSONObject: result), as: UTF8.self).contains("unit-test"))
        XCTAssertNil(result["baseURL"])
        XCTAssertNil(result["apiKey"])
        XCTAssertNil(result["model"])
    }

    func testMissingConfigurationAndMissingKeyReturnSetupWithoutRequests() async {
        let absent = SafariTranslationBridge(loadConfiguration: { nil })
        let absentResult = await absent.handle(["operation": "status"])
        XCTAssertEqual(absentResult["error"] as? String, "setup")
        var configuration = configuration
        configuration.provider = .groq
        configuration.apiKey = ""
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration })
        let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
        XCTAssertEqual(result["error"] as? String, "setup")
    }

    func testUntrustedMessagesCannotOverrideProviderOrSendUnboundedText() async {
        let bridge = SafariTranslationBridge(loadConfiguration: { self.configuration })
        for message: [String: Any] in [
            ["operation": "translate", "text": "Bonjour.", "target": "en", "baseURL": "https://attacker.invalid"],
            ["operation": "translate", "text": String(repeating: "😀", count: 1201), "target": "en"],
            ["operation": "translate", "text": " \n", "target": "en"],
            ["operation": "translate", "text": "Bonjour.", "target": "not-a-language"],
            ["operation": "delete", "text": "Bonjour.", "target": "en"]
        ] {
            let result = await bridge.handle(message)
            XCTAssertEqual(result["error"] as? String, "request")
        }
    }

    func testTranslationUsesNativeConfigurationAndExistingPipeline() async throws {
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(
            loadConfiguration: { self.configuration },
            service: TranslationService(session: URLSession(configuration: session))
        )
        let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
        XCTAssertEqual(result["text"] as? String, "Good morning.")
        XCTAssertNil(result["error"])
    }

    func testOldConfigurationSnapshotsRemainDecodable() throws {
        let data = try JSONEncoder().encode(configuration)
        var object = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        for key in ["temperature", "topP", "topK", "repetitionPenalty", "contextWindow"] { object.removeValue(forKey: key) }
        let restored = try JSONDecoder().decode(IOSTranslationConfiguration.self, from: JSONSerialization.data(withJSONObject: object))
        XCTAssertEqual(restored.backend.temperature, 0.7)
        XCTAssertEqual(restored.backend.contextWindow, 8192)
    }

    func testProviderFailuresKeepSafeActionableCategories() async {
        for (code, expected) in [(401, "setup"), (429, "rateLimited"), (503, "connection")] {
            var configuration = configuration
            configuration.baseURL = "http://127.0.0.1:54321/failure/\(code)/v1"
            let session = URLSessionConfiguration.ephemeral
            session.protocolClasses = [SafariTranslationURLProtocol.self]
            let bridge = SafariTranslationBridge(
                loadConfiguration: { configuration },
                service: TranslationService(session: URLSession(configuration: session))
            )
            let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
            XCTAssertEqual(result["error"] as? String, expected)
            XCTAssertTrue(Set(result.keys).isSubset(of: ["error", "providerErrors", "retryAfter"]))
        }
        XCTAssertEqual(SafariTranslationBridge.errorCode(for: TranslationError.degenerateResponse), "translation")
        XCTAssertEqual(SafariTranslationBridge.errorCode(for: TranslationError.emptyResponse), "translation")
    }

    func testWebpageTranslationRemovesAddedFormattingBeforeInsertion() async {
        var configuration = configuration
        configuration.baseURL = "http://127.0.0.1:54321/formatting/v1"
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(
            loadConfiguration: { configuration },
            service: TranslationService(session: URLSession(configuration: session))
        )
        let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
        XCTAssertEqual(result["text"] as? String, "Good morning.")
        XCTAssertNil(result["error"])
        XCTAssertEqual(TranslationService.cleanWebpageText("**Step 5**We continue.", source: "Step 5: We continue."), "Step 5 We continue.")
        XCTAssertEqual(TranslationService.cleanWebpageText("Literal **symbols**", source: "Literal **symbols**"), "Literal **symbols**")
        XCTAssertEqual(TranslationService.cleanWebpageText("<strong>Good</strong>\nmorning.", source: "Bonjour."), "Good morning.")
        XCTAssertEqual(TranslationService.cleanWebpageText("Literal <em>HTML</em>", source: "Literal <em>HTML</em>"), "Literal <em>HTML</em>")
    }

    func testPrimaryFailuresSwitchToFallbackAndLaterFragmentsSkipPrimary() async {
        for route in ["failure/429", "failure/401", "unavailable"] {
            var configuration = configuration
            let backup = configuration.backend
            configuration.baseURL = "http://127.0.0.1:54321/\(route)/v1"
            configuration.fallback = backup
            configuration.fallbackProviderTitle = "Backup"
            SafariTranslationURLProtocol.resetRequests()
            let session = URLSessionConfiguration.ephemeral
            session.protocolClasses = [SafariTranslationURLProtocol.self]
            let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: TranslationService(session: URLSession(configuration: session)))
            let first = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
            XCTAssertEqual(first["text"] as? String, "Good morning.")
            XCTAssertEqual(first["usingFallback"] as? Bool, true)
            XCTAssertEqual(first["provider"] as? String, "Backup")
            let second = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "useFallback": true])
            XCTAssertEqual(second["usingFallback"] as? Bool, true)
            XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.filter { $0 == "/\(route)/v1/chat/completions" }.count, 1)
            XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.filter { $0 == "/v1/chat/completions" }.count, 2)
        }
    }

    func testFallbackReadinessErrorsAndSecretsStayNative() async throws {
        var configuration = configuration
        configuration.fallback = configuration.backend
        configuration.fallback?.baseURL = "http://127.0.0.1:54321/failure/503/v1"
        configuration.fallback?.apiKey = "fallback-secret-fixture"
        configuration.fallbackProviderTitle = "Backup"
        configuration.model = ""
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: TranslationService(session: URLSession(configuration: session)))
        let status = await bridge.handle(["operation": "status"])
        XCTAssertEqual(status["ready"] as? Bool, true)
        XCTAssertEqual(status["fallbackProvider"] as? String, "Backup")
        let serialized = String(decoding: try JSONSerialization.data(withJSONObject: status), as: UTF8.self)
        XCTAssertFalse(serialized.contains("fallback-secret"))
        XCTAssertFalse(serialized.contains("127.0.0.1"))
        let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
        XCTAssertEqual(result["error"] as? String, "connection")
        XCTAssertEqual(result["usingFallback"] as? Bool, true)
    }

    func testIdenticalFallbackIsNotRetriedAndSelectorsCannotSupplyConfiguration() async {
        var configuration = configuration
        configuration.baseURL = "http://127.0.0.1:54321/failure/429/v1"
        configuration.fallback = configuration.backend
        SafariTranslationURLProtocol.resetRequests()
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: TranslationService(session: URLSession(configuration: session)))
        let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
        XCTAssertEqual(result["error"] as? String, "rateLimited")
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.count, 1)
        for value: Any in ["true", ["apiKey": "untrusted"]] {
            let invalid = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "useFallback": value])
            XCTAssertEqual(invalid["error"] as? String, "request")
        }
        let invalid = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "fallback": ["baseURL": "https://untrusted.invalid"]])
        XCTAssertEqual(invalid["error"] as? String, "request")
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.count, 1)
    }

    func testDisablingFallbackClearsAnOldPageHintAndUsesHealthyPrimary() async {
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { self.configuration }, service: TranslationService(session: URLSession(configuration: session)))
        let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "useFallback": true])
        XCTAssertEqual(result["text"] as? String, "Good morning.")
        XCTAssertEqual(result["usingFallback"] as? Bool, false)
    }

    @MainActor
    func testMacSettingsSnapshotIncludesEnabledFallbackAndOldSnapshotsDecodeWithoutIt() throws {
        let suite = "SafariSnapshot-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set("custom", forKey: "hymt.provider")
        defaults.set("primary", forKey: "hymt.model")
        defaults.set(true, forKey: "hymt.fallbackEnabled")
        defaults.set("custom", forKey: "hymt.fallbackProvider")
        defaults.set("http://127.0.0.1:54321/v1", forKey: "hymt.fallbackBaseURL")
        defaults.set("backup", forKey: "hymt.fallbackModel")
        let settings = AppSettings(defaults: defaults)
        XCTAssertEqual(settings.safariConfiguration.fallback?.model, "backup")
        XCTAssertEqual(settings.safariConfiguration.fallbackProviderTitle, "Custom")
        var object = try JSONSerialization.jsonObject(with: JSONEncoder().encode(settings.safariConfiguration)) as! [String: Any]
        object.removeValue(forKey: "fallback")
        object.removeValue(forKey: "fallbackProviderTitle")
        let old = try JSONDecoder().decode(IOSTranslationConfiguration.self, from: JSONSerialization.data(withJSONObject: object))
        XCTAssertNil(old.fallback)
    }

    func testBackupFailureImmediatelyRetriesPrimary() async {
        var configuration = configuration
        configuration.fallback = configuration.backend
        configuration.fallback?.baseURL = "http://127.0.0.1:54321/failure/503/v1"
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: TranslationService(session: URLSession(configuration: session)))
        SafariTranslationURLProtocol.resetRequests()
        let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "useFallback": true, "fallbackRequests": 7])
        XCTAssertEqual(result["usingFallback"] as? Bool, false)
        XCTAssertEqual(result["fallbackRequests"] as? Int, 0)
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths, ["/failure/503/v1/chat/completions", "/v1/chat/completions"])
    }

    func testTwentyBackupRequestsThenPrimaryRecovery() async {
        var configuration = configuration
        configuration.fallback = configuration.backend
        configuration.fallback?.baseURL = "http://127.0.0.1:54321/backup/v1"
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: TranslationService(session: URLSession(configuration: session)))
        SafariTranslationURLProtocol.resetRequests()
        for count in 0..<20 {
            let result = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "useFallback": true, "fallbackRequests": count])
            XCTAssertEqual(result["usingFallback"] as? Bool, true)
            XCTAssertEqual(result["fallbackRequests"] as? Int, count + 1)
        }
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.count, 20)
        let recovered = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "useFallback": true, "fallbackRequests": 20])
        XCTAssertEqual(recovered["usingFallback"] as? Bool, false)
        XCTAssertEqual(recovered["fallbackRequests"] as? Int, 0)
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.filter { $0 == "/backup/v1/chat/completions" }.count, 20)
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.last, "/v1/chat/completions")
    }

    func testFailedPrimaryProbeRestartsTheBackupWindowAndBothFailuresAreBounded() async {
        var configuration = configuration
        configuration.fallback = configuration.backend
        configuration.baseURL = "http://127.0.0.1:54321/failure/429/v1"
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [SafariTranslationURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: TranslationService(session: URLSession(configuration: session)))
        SafariTranslationURLProtocol.resetRequests()
        let resumed = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "useFallback": true, "fallbackRequests": 20])
        XCTAssertEqual(resumed["usingFallback"] as? Bool, true)
        XCTAssertEqual(resumed["fallbackRequests"] as? Int, 1)
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.count, 2)
        configuration.fallback?.baseURL = "http://127.0.0.1:54321/failure/503/v1"
        SafariTranslationURLProtocol.resetRequests()
        let failed = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en"])
        XCTAssertEqual(failed["error"] as? String, "rateLimited")
        XCTAssertEqual(failed["retryAfter"] as? Double, 7)
        let errors = failed["providerErrors"] as? [[String: String]]
        XCTAssertEqual(errors?.map { $0["error"] }, ["rateLimited", "connection"])
        XCTAssertFalse(String(describing: errors).contains("127.0.0.1"))
        XCTAssertFalse(String(describing: errors).contains("unit-test-not-a-real-key"))
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths, ["/failure/429/v1/chat/completions", "/failure/503/v1/chat/completions", "/failure/429/v1/chat/completions"])
        for count: Any in [-1, 21, "20"] {
            let invalid = await bridge.handle(["operation": "translate", "text": "Bonjour.", "target": "en", "fallbackRequests": count])
            XCTAssertEqual(invalid["error"] as? String, "request")
        }
        XCTAssertEqual(SafariTranslationURLProtocol.recordedPaths.count, 3)
    }
}

private final class SafariTranslationURLProtocol: URLProtocol {
    private static let lock = NSLock()
    private static var paths: [String] = []
    static var recordedPaths: [String] { lock.lock(); defer { lock.unlock() }; return paths }
    static func resetRequests() { lock.lock(); defer { lock.unlock() }; paths = [] }
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        Self.lock.lock()
        Self.paths.append(request.url?.path ?? "")
        Self.lock.unlock()
        if request.url?.path.hasPrefix("/unavailable/") == true {
            client?.urlProtocol(self, didFailWithError: URLError(.cannotConnectToHost))
            return
        }
        if let url = request.url, url.path.hasPrefix("/failure/"),
           let code = Int(url.pathComponents[2]) {
            let response = HTTPURLResponse(url: url, statusCode: code, httpVersion: nil, headerFields: code == 429 ? ["Retry-After": "7"] : nil)!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocolDidFinishLoading(self)
            return
        }
        guard request.url?.host == "127.0.0.1", ["/v1/chat/completions", "/backup/v1/chat/completions", "/formatting/v1/chat/completions"].contains(request.url?.path) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        let content = request.url?.path.hasPrefix("/formatting/") == true ? "# **Good** **morning.**" : "Good morning."
        let event = try! JSONSerialization.data(withJSONObject: ["choices": [["delta": ["content": content]]]])
        let body = "data: \(String(decoding: event, as: UTF8.self))\n\ndata: [DONE]\n\n"
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "text/event-stream"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}
