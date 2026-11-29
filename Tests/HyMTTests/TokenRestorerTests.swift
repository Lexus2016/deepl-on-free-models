import XCTest
@testable import HyMT

final class TokenRestorerTests: XCTestCase {
    func testProtectedOnlyCellsDoNotNeedTranslationButProseDoes() {
        for text in ["openai/gpt-4o", " gpt-oss-120b ($0.25) ", "https://example.com", "admin@example.com", "`GROQ_API_KEY`", "1,234.50", "qwen/qwen3.7-flash — 128000"] {
            XCTAssertTrue(TokenRestorer.containsOnlyProtectedText(text), text)
        }
        for text in ["Read/Write", "Yes/No", "high/low-risk", "either/or-maybe", "Read openai/gpt-4o", "128K context", "Прочитайте gpt-4o", "Cloud providers"] {
            XCTAssertFalse(TokenRestorer.containsOnlyProtectedText(text), text)
        }
    }

    func testRestoresURL() {
        let source = "Groq (ключ: console.groq.com/keys):"
        let translated = "Groq (key: console.grole.com/keys)"
        let restored = TokenRestorer.restore(source: source, translated: translated)
        XCTAssertEqual(restored, "Groq (key: console.groq.com/keys)")
    }

    func testRestoresModelIDs() {
        let source = "tencent/hy-mt2-7b, qwen/qwen3.7-flash — model"
        let translated = "Tencent/HY-MT2-7B, QWEN/QWEN3.7-FLASH — model"
        let restored = TokenRestorer.restore(source: source, translated: translated)
        XCTAssertEqual(restored, "tencent/hy-mt2-7b, qwen/qwen3.7-flash — model")
    }

    func testMismatchReturnsNil() {
        let source = "See console.groq.com/keys"
        let translated = "No link here"
        XCTAssertNil(TokenRestorer.restore(source: source, translated: translated))
    }

    func testEscapedModelSlashIsRestoredAsOneWholeIdentifier() {
        // A copied JSON escape must not cause a second provider prefix to be inserted.
        // Скопійоване екранування JSON не має спричиняти повторне додавання префікса сервісу.
        for value in [#"Модель: openai\/gpt-4o."#, #"Модель: openai\\/gpt-4o."#] {
            XCTAssertEqual(TokenRestorer.restore(source: "Model: openai/gpt-4o.", translated: value), "Модель: openai/gpt-4o.")
        }
    }

    func testPunctuationIsKept() {
        let source = "Cloud providers:"
        let translated = "Cloud providers"
        XCTAssertEqual(
            TokenRestorer.preserveTrailingPunctuation(source: source, translated: translated),
            "Cloud providers:"
        )
    }

    func testWrongPunctuationIsReplaced() {
        let source = "Cloud providers:"
        let translated = "Cloud providers."
        XCTAssertEqual(
            TokenRestorer.preserveTrailingPunctuation(source: source, translated: translated),
            "Cloud providers:"
        )
    }

    func testMultiLabelDomainIsRestored() {
        let source = "Сайт example.com.ua працює"
        let translated = "The site example.com works"
        let restored = TokenRestorer.restore(source: source, translated: translated)
        XCTAssertEqual(restored, "The site example.com.ua works")
    }

    func testEmailIsRestored() {
        let source = "Напишіть на admin@example.com"
        let translated = "Write to admin@example.org"
        let restored = TokenRestorer.restore(source: source, translated: translated)
        XCTAssertEqual(restored, "Write to admin@example.com")
    }

    func testSentencePeriodIsNotPartOfURL() {
        let source = "Відкрийте https://example.com."
        let translated = "Open https://example.com"
        let restored = TokenRestorer.restore(source: source, translated: translated)
        XCTAssertEqual(restored, "Open https://example.com")
        XCTAssertEqual(
            TokenRestorer.preserveTrailingPunctuation(source: source, translated: restored ?? ""),
            "Open https://example.com."
        )
    }

    func testMarkdownLinkTargetIsRestored() {
        let source = "[key](https://example.com/keys)"
        let translated = "[key](https://example.com/keys)"
        XCTAssertEqual(TokenRestorer.restore(source: source, translated: translated), translated)
    }

    func testInlineCodeIsProtected() {
        let source = "Use `console.groq.com/keys` here"
        let translated = "Use `console.groq.com/keys` here"
        XCTAssertEqual(TokenRestorer.restore(source: source, translated: translated), translated)
    }

    func testHyphenatedModelIDIsProtected() {
        let source = "gpt-oss-120b — ~3000 tokens per second"
        let translated = "GPT-OSS-120B — ~3000 tokens per second"
        XCTAssertEqual(
            TokenRestorer.restore(source: source, translated: translated),
            "gpt-oss-120b — ~3000 tokens per second"
        )
    }

    func testUnicodeHyphenInModelIDIsRestored() {
        let source = "Hy-MT2 7B model"
        let translated = "Hy\u{2011}MT2 7B model"
        XCTAssertEqual(
            TokenRestorer.restore(source: source, translated: translated),
            "Hy-MT2 7B model"
        )
    }

    func testSourceUnicodeHyphenSurvives() {
        let source = "Hy\u{2011}MT2 7B model"
        let translated = "Hy-MT2 7B model"
        XCTAssertEqual(
            TokenRestorer.restore(source: source, translated: translated),
            "Hy\u{2011}MT2 7B model"
        )
    }

    /// A model id that ends a sentence must not be read as a different token
    /// count — that used to send the whole line back to the source language.
    func testModelIDAtEndOfSentenceIsRestored() {
        let source = "Styles Auto / Literal / Natural and tones Default / Formal / Casual, matching the Hy-MT2 model card."
        let translated = "Стилі Авто / Дослівний / Натуральний та тони За замовчуванням / Формальний / Неформальний, відповідно до картки моделі Hy-MT2."
        XCTAssertEqual(
            TokenRestorer.restore(source: source, translated: translated),
            translated
        )
    }

    func testHyphenatedIDBeforePeriodIsRestoredExactly() {
        let source = "The engine is Hy-MT2."
        let translated = "Рушій — hy\u{2011}mt2."
        XCTAssertEqual(
            TokenRestorer.restore(source: source, translated: translated),
            "Рушій — Hy-MT2."
        )
    }

    func testModelIDBeforeCommaIsRestored() {
        let source = "Hy-MT2, our translator"
        let translated = "hy-mt2, наш перекладач"
        XCTAssertEqual(
            TokenRestorer.restore(source: source, translated: translated),
            "Hy-MT2, наш перекладач"
        )
    }

    /// The model sometimes repeats an id in parentheses. The translation is
    /// still usable, so it must not fall back to the untranslated line.
    func testRepeatedTokenKeepsTranslation() {
        let source = "Model Hy-MT2 here"
        let translated = "Модель Hy-MT2 (Hy-MT2) тут"
        XCTAssertEqual(
            TokenRestorer.restore(source: source, translated: translated),
            translated
        )
    }

    func testDroppedTokenStillFallsBack() {
        let source = "Download from example.com/keys now"
        let translated = "Завантажте звідси зараз"
        XCTAssertNil(TokenRestorer.restore(source: source, translated: translated))
    }
}
