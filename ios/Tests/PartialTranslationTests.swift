import XCTest
@testable import DeepL_oFM

@MainActor
final class PartialTranslationTests: XCTestCase {
    private var configuration: IOSTranslationConfiguration {
        // Apple translates paragraph by paragraph here; an empty model makes every provider request fail.
        // Apple перекладає абзаци по черзі; порожня модель робить кожен запит до сервісу помилкою.
        IOSTranslationConfiguration(provider: .custom, baseURL: "http://127.0.0.1:9/v1", model: "",
            apiKey: "", targetCode: "uk", interfaceLanguage: .en, style: .auto, tone: .standard, preferLocalTranslation: true)
    }

    private func model(_ translate: @escaping AppleTranslationEngine.Translate) -> TranslationModel {
        TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: translate)))
    }

    private func wait(_ condition: () -> Bool) async throws {
        for _ in 0..<200 where !condition() { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(condition())
    }

    func testFinishedLinesAppearBeforeTheEndAndSurviveStop() async throws {
        let model = model { text, _, _ in
            if text.hasPrefix("Second") { try await Task.sleep(for: .seconds(60)) }
            return "Перший рядок."
        }
        model.sourceText = "First line here.\n\nSecond line here."
        var saved = 0
        model.translate(configuration: configuration, sourceCode: "en") { _, _, _ in saved += 1 }
        try await wait { !model.translatedText.isEmpty }
        XCTAssertTrue(model.isTranslating)
        XCTAssertFalse(model.isIncomplete)
        XCTAssertEqual(model.translatedText, "Перший рядок.")

        model.cancel()
        XCTAssertFalse(model.isTranslating)
        XCTAssertTrue(model.isIncomplete)
        XCTAssertEqual(model.translatedText, "Перший рядок.")
        XCTAssertNil(model.errorMessage)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(saved, 0)
        XCTAssertEqual(model.translatedText, "Перший рядок.")

        model.invalidateResult()
        XCTAssertFalse(model.isIncomplete)
        XCTAssertTrue(model.translatedText.isEmpty)
    }

    func testAnErrorKeepsFinishedLinesMarkedIncompleteAndOutOfHistory() async throws {
        let model = model { text, _, _ in
            if text.hasPrefix("Second") { return nil }
            return "Перший рядок."
        }
        model.sourceText = "First line here.\n\nSecond line here."
        var saved = 0
        model.translate(configuration: configuration, sourceCode: "en") { _, _, _ in saved += 1 }
        try await wait { !model.isTranslating }
        XCTAssertNotNil(model.errorMessage)
        XCTAssertTrue(model.isIncomplete)
        XCTAssertEqual(model.translatedText, "Перший рядок.")
        XCTAssertEqual(saved, 0)
    }

    func testCompleteResultIsSavedOnceAndKeepsTheListNumber() async throws {
        let session = URLSessionConfiguration.ephemeral
        session.protocolClasses = [StubProvider.self]
        defer { StubProvider.reset() }
        let model = TranslationModel(service: TranslationService(session: URLSession(configuration: session)))
        model.sourceText = "1. Download"
        var remote = configuration
        remote.model = "m"
        remote.preferLocalTranslation = false
        var saved = 0
        model.translate(configuration: remote, sourceCode: "en") { _, _, _ in saved += 1 }
        try await wait { !model.isTranslating }
        XCTAssertNil(model.errorMessage)
        XCTAssertFalse(model.isIncomplete)
        XCTAssertEqual(saved, 1)
        XCTAssertEqual(model.faithfulText, "1. Завантажити")
        XCTAssertEqual(model.plainText, "1. Завантажити")
    }

    func testReplacementKeepsEverythingTheSourceHad() {
        for text in ["Список:\n\n1. Молоко\n2. Хліб\n\n- Подзвонити мамі", "- Привіт, як ти?\n- Добре.",
                     "2026. Був гарний рік", "Встановіть __init__ і `x*y`", "5 * 3 * 2", "# Заголовок\n> цитата"] {
            XCTAssertEqual(IOSMarkdown.faithful(text, source: text), text)
        }
    }

    func testReplacementDropsOnlyMarkupTheModelAdded() {
        XCTAssertEqual(IOSMarkdown.faithful("# Заголовок\n\n- **Молоко** та `хліб`", source: "Title\n\nMilk and bread"), "Заголовок\n\n- Молоко та хліб")
        XCTAssertEqual(IOSMarkdown.faithful("3. Stock", source: "3rd floor"), "3. Stock")
        XCTAssertEqual(IOSMarkdown.faithful("1. **Молоко**\n2. Хліб", source: "1. Milk\n2. Bread"), "1. Молоко\n2. Хліб")
        XCTAssertEqual(IOSMarkdown.withEdges(of: "\n  Milk\n\n", "Молоко"), "\n  Молоко\n\n")
    }

    func testTextOnlyKeepsListNumbersAndBlankLines() {
        XCTAssertEqual(IOSMarkdown.plain("## Список\n\n1. **Молоко**\n2. Хліб\n\n- Чай"), "Список\n\n1. Молоко\n2. Хліб\n\n- Чай")
    }
}
