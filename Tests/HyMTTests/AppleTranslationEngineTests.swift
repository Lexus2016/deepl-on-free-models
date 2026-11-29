import Foundation
import XCTest
@testable import HyMT

final class AppleTranslationEngineTests: XCTestCase {
    private var configuration: IOSTranslationConfiguration {
        IOSTranslationConfiguration(provider: .groq, baseURL: "https://unused.invalid", model: "",
            apiKey: "", targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard,
            preferLocalTranslation: true)
    }
    private var target: Language { Language.with(code: "uk")! }

    func testLocalStreamAndBlockWorkWithoutModelOrKey() async throws {
        let service = TranslationService(apple: AppleTranslationEngine(translate: { text, source, target in
            XCTAssertEqual(text, "The river bank."); XCTAssertEqual(target, "uk")
            return "Берег річки."
        }))
        let config = configuration.backend
        let result = try await service.translateBlock(text: "The river bank.", style: .auto, tone: .standard, target: target, config: config)
        XCTAssertEqual(result.text, "Берег річки.")
        var text = "", engine = ""
        for try await event in service.stream(text: "The river bank.", style: .auto, tone: .standard, target: target, config: config) {
            if case .chunk(let value) = event { text += value }
            if case .engine(let title) = event { engine = title }
        }
        XCTAssertEqual(text, "Берег річки."); XCTAssertEqual(engine, "Apple")
    }

    func testUnavailableOrFailedLocalUsesExistingProviderError() async {
        for adapter: AppleTranslationEngine.Translate in [{ _, _, _ in nil }, { _, _, _ in throw URLError(.cannotConnectToHost) }] {
            let service = TranslationService(apple: AppleTranslationEngine(translate: adapter))
            do {
                _ = try await service.translateBlock(text: "The river bank.", style: .auto, tone: .standard, target: target, config: configuration.backend)
                XCTFail("Expected existing missing model error / Очікується помилка відсутньої моделі")
            } catch TranslationError.emptyModel { } catch { XCTFail("Unexpected / Неочікувано: \(error)") }
        }
    }

    func testExplicitStyleToneMarkdownAndDisabledSettingNeverUseApple() async throws {
        let service = TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in
            XCTFail("Explicit options must keep provider / Явні параметри зберігають сервіс"); return nil
        }))
        var disabled = configuration.backend; disabled.preferLocalTranslation = false
        for (text, style, tone, config) in [
            ("Text", TranslationStyle.literal, TranslationTone.standard, configuration.backend),
            ("Text", .natural, .standard, configuration.backend),
            ("Text", .auto, .formal, configuration.backend),
            ("**Text**", .auto, .standard, configuration.backend),
            ("Text", .auto, .standard, disabled)
        ] {
            let result = try await service.localTranslation(text: text, style: style, tone: tone, target: target, config: config)
            XCTAssertNil(result)
        }
    }

    func testCancellationNeverFallsThroughToMissingKeyOrModel() async {
        let service = TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in throw CancellationError() }))
        do {
            _ = try await service.translateBlock(text: "The river bank.", style: .auto, tone: .standard, target: target, config: configuration.backend)
            XCTFail("Expected cancellation / Очікується скасування")
        } catch is CancellationError { } catch { XCTFail("Unexpected / Неочікувано: \(error)") }
    }

    func testAppleSafariSuccessLeavesRecoveryCounterUntouched() async {
        let bridge = SafariTranslationBridge(loadConfiguration: { self.configuration },
            service: TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in "Берег річки." })))
        let result = await bridge.handle(["operation": "translate", "text": "The river bank.", "target": "uk", "useFallback": true, "fallbackRequests": 20])
        XCTAssertEqual(result["text"] as? String, "Берег річки.")
        XCTAssertEqual(result["local"] as? Bool, true)
        XCTAssertEqual(result["fallbackRequests"] as? Int, 20)
        XCTAssertEqual(result["usingFallback"] as? Bool, true)
    }

    func testStrictContextMappingRejectsMissingReorderedEmptyAndHTMLRuns() throws {
        let source = ["The ", "bank", " of the river."]
        let valid = #"[{"id":0,"text":"На "},{"id":1,"text":"березі"},{"id":2,"text":" річки."}]"#
        XCTAssertEqual(try TranslationService.validateWebpageRuns(valid, source: source, target: target), ["На ", "березі", " річки."])
        for invalid in [
            #"[{"id":0,"text":"На"},{"id":2,"text":"річки"},{"id":1,"text":"березі"}]"#,
            #"[{"id":0,"text":"На"},{"id":1,"text":""},{"id":2,"text":"річки"}]"#,
            #"[{"id":0,"text":"На"},{"id":1,"text":"<b>березі</b>"},{"id":2,"text":"річки"}]"#,
            #"[{"id":0,"text":"На"},{"id":1,"text":"березі"}]"#,
            "```json\n" + valid + "\n```"
        ] { XCTAssertThrowsError(try TranslationService.validateWebpageRuns(invalid, source: source, target: target)) }
    }

    func testAppleLostMarkersAreRejectedAndCompleteMarkersPreserveMapping() async throws {
        let runs = ["I sat on the ", "bank", " of the river."]
        let lost = TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in "Я сидів на березі річки." }))
        let rejected = try await lost.localWebpageRuns(runs, target: target, config: configuration.backend)
        XCTAssertNil(rejected)
        let intact = TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in
            "⟦0⟧Я сидів на ⟦/0⟧⟦1⟧березі⟦/1⟧⟦2⟧ річки.⟦/2⟧"
        }))
        let accepted = try await intact.localWebpageRuns(runs, target: target, config: configuration.backend)
        XCTAssertEqual(accepted, ["Я сидів на ", "березі", " річки."])
    }

    func testLocalStreamPreservesBlankLinesAndReportsIncrementalProgress() async throws {
        let service = TranslationService(apple: AppleTranslationEngine(translate: { text, _, _ in
            XCTAssertFalse(text.contains("\n"))
            return "Переклад."
        }))
        var output = "", progress: [Int] = []
        for try await event in service.stream(text: "First line.\n\nSecond line.", style: .auto, tone: .standard, target: target, config: configuration.backend) {
            if case .chunk(let value) = event { output += value }
            if case .progress(let value, let total) = event { XCTAssertEqual(total, 2); progress.append(value) }
        }
        XCTAssertEqual(output, "Переклад.\n\nПереклад.")
        XCTAssertEqual(progress, [0, 1, 2])
    }

    func testWebpageLiteralMarkdownCanUseAppleAndMappingRestoresProtectedTokens() async throws {
        let service = TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in "Видимий **текст**." }))
        let result = try await service.localWebpageRuns(["Visible **text**."], target: target, config: configuration.backend)
        XCTAssertEqual(result, ["Видимий **текст**."])
        let output = #"[{"id":0,"text":"Відкрити "},{"id":1,"text":"example.com"}]"#
        XCTAssertEqual(try TranslationService.validateWebpageRuns(output, source: ["Open ", "EXAMPLE.com"], target: target), ["Відкрити ", "EXAMPLE.com"])
        XCTAssertThrowsError(try TranslationService.validateWebpageRuns(#"[{"id":0,"text":"Текст"},{"id":1,"text":""}]"#, source: ["Text", ", "], target: target))
    }

    func testContextRunsUseOneNativeProviderRequestAndRejectBrowserMismatch() async throws {
        var config = configuration
        config.model = "fixture"; config.apiKey = "fixture-key"; config.preferLocalTranslation = false
        let session = URLSessionConfiguration.ephemeral; session.protocolClasses = [ContextRunURLProtocol.self]
        let bridge = SafariTranslationBridge(loadConfiguration: { config }, service: TranslationService(session: URLSession(configuration: session)))
        ContextRunURLProtocol.requests = []
        let source = ["I sat on the ", "bank", " of the river."]
        let result = await bridge.handle(["operation": "translate", "text": source.joined(), "runs": source, "target": "uk"])
        XCTAssertEqual(result["runs"] as? [String], ["Я сидів на ", "березі", " річки."])
        XCTAssertEqual(ContextRunURLProtocol.requests.count, 1)
        XCTAssertTrue(ContextRunURLProtocol.requests[0].contains("I sat on the"))
        XCTAssertTrue(ContextRunURLProtocol.requests[0].contains(" of the river."))
        let invalid = await bridge.handle(["operation": "translate", "text": "different text", "runs": source, "target": "uk"])
        XCTAssertEqual(invalid["error"] as? String, "request")
        XCTAssertEqual(ContextRunURLProtocol.requests.count, 1)
    }

    func testInstalledMacAppleProductServiceWhenExplicitlyEnabled() async throws {
        guard ProcessInfo.processInfo.environment["DEEPLOFM_TEST_INSTALLED_APPLE"] == "1" else {
            throw XCTSkip("Enable installed-model integration / Увімкніть перевірку встановлених моделей")
        }
        let service = TranslationService()
        let start = ContinuousClock.now
        let result = try await service.translateBlock(text: "The bank is next to the river.", style: .auto, tone: .standard,
            target: target, config: configuration.backend, sourceLanguage: Language.with(code: "en"))
        XCTAssertFalse(result.warning)
        XCTAssertTrue(TranslationService.hasTargetScript(result.text, target: "uk"))
        print("Installed Apple product service / Служба перекладу Apple: \(result.text); \(start.duration(to: .now))")
        let bridge = SafariTranslationBridge(loadConfiguration: { self.configuration })
        let response = await bridge.handle(["operation": "translate", "text": "The bank is next to the river.", "target": "uk"])
        XCTAssertEqual(response["local"] as? Bool, true)
        XCTAssertNotNil(response["text"])
    }
}

private final class ContextRunURLProtocol: URLProtocol {
    static var requests: [String] = []
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        var body = request.httpBody ?? Data()
        if let stream = request.httpBodyStream {
            stream.open(); defer { stream.close() }
            var bytes = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let count = stream.read(&bytes, maxLength: bytes.count)
                if count <= 0 { break }; body.append(contentsOf: bytes.prefix(count))
            }
        }
        Self.requests.append(String(decoding: body, as: UTF8.self))
        let content = #"[{"id":0,"text":"Я сидів на "},{"id":1,"text":"березі"},{"id":2,"text":" річки."}]"#
        let event = try! JSONSerialization.data(withJSONObject: ["choices": [["delta": ["content": content]]]])
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "text/event-stream"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(("data: " + String(decoding: event, as: UTF8.self) + "\n\ndata: [DONE]\n\n").utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() { }
}
