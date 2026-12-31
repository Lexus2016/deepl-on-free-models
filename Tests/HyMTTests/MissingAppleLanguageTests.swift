import XCTest
@testable import HyMT

/// A failure names the language whose download would have avoided it.
final class MissingAppleLanguageTests: XCTestCase {
    private let pair = AppleLanguagePair(source: "zh-Hans", target: "uk")!

    private func bridge(
        prefersLocal: Bool = true, apiKey: String = "", missing: AppleLanguagePair?,
        opened: @escaping @Sendable (URL) -> Bool = { _ in true }
    ) -> SafariTranslationBridge {
        let configuration = IOSTranslationConfiguration(
            provider: .groq, baseURL: "http://127.0.0.1:1", model: "test", apiKey: apiKey,
            targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard,
            preferLocalTranslation: prefersLocal
        )
        let apple = AppleTranslationEngine(translate: { _, _, _ in nil }, missingPair: { _, _ in missing })
        var bridge = SafariTranslationBridge(loadConfiguration: { configuration },
                                             service: TranslationService(apple: apple))
        bridge.openApp = opened
        return bridge
    }

    private let message: [String: Any] = ["operation": "translate", "text": "全部分类", "target": "uk"]

    func testFailureNamesTheMissingLanguage() async {
        // Without a key the provider is not ready: the download is the only way out.
        for apiKey in ["", "key"] {
            let answer = await bridge(apiKey: apiKey, missing: pair).handle(message)
            XCTAssertNotNil(answer["error"])
            let missing = answer["missingLanguage"] as? [String: String]
            XCTAssertEqual(missing?["source"], "zh-Hans")
            XCTAssertEqual(missing?["target"], "uk")
            XCTAssertEqual(missing?["title"], pair.title(in: .uk))
        }
    }

    func testNothingIsOfferedWhenNoLanguageIsMissingOrLocalIsOff() async {
        let none = await bridge(missing: nil).handle(message)
        XCTAssertNil(none["missingLanguage"])
        let off = await bridge(prefersLocal: false, missing: pair).handle(message)
        XCTAssertNil(off["missingLanguage"])
    }

    func testDownloadOpensTheAppOnlyForPlainLanguageCodes() async {
        let opened = Opened()
        let bridge = bridge(missing: nil, opened: { opened.add($0); return true })
        let answer = await bridge.handle(["operation": "downloadLanguage", "source": "zh-Hans", "target": "uk"])
        XCTAssertEqual(answer["opened"] as? Bool, true)
        XCTAssertEqual(opened.urls.compactMap(AppleLanguagePair.init(url:)), [pair])
        for source in ["", "uk", "zh&target=de", "https://example.com"] {
            let refused = await bridge.handle(["operation": "downloadLanguage", "source": source, "target": "uk"])
            XCTAssertEqual(refused["error"] as? String, "request")
        }
        XCTAssertEqual(opened.urls.count, 1)
    }

    func testOtherLinksAreIgnored() {
        for link in ["deeplofm://other?source=zh&target=uk", "https://apple-language?source=zh&target=uk",
                     "deeplofm://apple-language?source=zh"] {
            XCTAssertNil(AppleLanguagePair(url: URL(string: link)!), link)
        }
    }

    func testAShortLatinFragmentNamesNoLanguage() async {
        let pair = await AppleTranslationEngine.downloadablePair("Menu", target: "uk")
        XCTAssertNil(pair)
    }

    private final class Opened: @unchecked Sendable {
        private let lock = NSLock()
        private var stored: [URL] = []
        var urls: [URL] { lock.withLock { stored } }
        func add(_ url: URL) { lock.withLock { stored.append(url) } }
    }
}
