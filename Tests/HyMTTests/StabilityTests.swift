import AppKit
import SwiftUI
import XCTest
@testable import HyMT

/// Regressions found by the December 2026 audit.
final class StabilityTests: XCTestCase {
    override func setUp() {
        super.setUp()
        ScriptedProvider.reset()
    }

    // MARK: - Correct translations must pass

    func testOrdinaryPhrasesAreNotMistakenForModelChatter() async throws {
        let cases = [
            ("Рекомендую цей ресторан.", "en", "I recommend this restaurant."),
            ("Не можу прийти завтра.", "en", "I cannot come tomorrow."),
            ("Дайте знати, якщо щось зміниться.", "en", "Let me know if anything changes."),
            ("Ich empfehle dieses Restaurant.", "en", "I recommend this restaurant."),
            ("If you need to cancel, call support.", "uk", "Якщо вам потрібно скасувати, зателефонуйте в підтримку."),
            ("Hopefully the parcel arrives today.", "uk", "Сподіваюся, посилка прийде сьогодні."),
            ("The kanji 猫 means cat.", "uk", "Кандзі 猫 означає «кіт»."),
            ("Das russische Wort «дача» ist bekannt.", "en", "The Russian word «дача» is well known."),
            ("The Russian letter ы is hard to pronounce.", "uk", "Російську літеру ы важко вимовити."),
            ("Das ist die Übersetzung des Textes.", "uk", "Це переклад тексту."),
            ("Of course, I will come.", "uk", "Звичайно, я прийду."),
            ("Of course I will come.", "uk", "Звичайно, я прийду."),
            ("Of course! I will come.", "uk", "Звичайно! Я прийду."),
            ("Переклад: 5 сторінок.", "en", "Translation: 5 pages."),
            ("GitHub", "uk", "GitHub"),
            ("iPhone 15 Pro", "uk", "iPhone 15 Pro"),
            ("Of course!", "uk", "Звичайно!"),
            ("Sure.", "uk", "Звісно."),
            ("Certo che vengo!", "uk", "Звісно! Прийду!"),
            ("¡Claro que vengo!", "uk", "Звісно! Прийду!"),
            ("Obviously I will come.", "uk", "Звичайно! Я прийду."),
            ("为贯彻落实党中央国务院关于深化供给侧结构性改革的决策部署，加快推进产业转型升级，特制定本实施方案。", "en", "In order to implement the decisions and arrangements of the CPC Central Committee and the State Council on deepening supply-side structural reform and to accelerate the transformation and upgrading of industry, this implementation plan is hereby formulated."),
            ("The United Nations Educational, Scientific and Cultural Organization headquarters", "zh", "联合国教科文组织总部"),
            ("北京是中国的首都。", "ja", "北京は中国の首都です。")
        ]
        for (source, target, answer) in cases {
            ScriptedProvider.reset { _ in answer }
            let result = try await translate(source, to: target)
            XCTAssertEqual(result.text, answer)
            XCTAssertEqual(result.warnings, 0, source)
            XCTAssertLessThanOrEqual(ScriptedProvider.prompts.count, 2, source)
        }
    }

    func testAddedOpenersAreRemoved() async throws {
        let cases = [
            ("The meeting has been moved to Thursday at noon.", "Sure! Here is the translation: Зустріч перенесено на четвер опівдні.", "Зустріч перенесено на четвер опівдні."),
            ("The meeting has been moved to Thursday at noon.", "Звісно! Ось переклад: Зустріч перенесено на четвер опівдні.", "Зустріч перенесено на четвер опівдні."),
            ("Note: the meeting has been moved to Thursday.", "Ось переклад: Примітка: зустріч перенесено на четвер.", "Примітка: зустріч перенесено на четвер."),
            ("Meeting at 10:30 tomorrow in the main office.", "Here is the translation: Зустріч завтра о 10:30 у головному офісі.", "Зустріч завтра о 10:30 у головному офісі."),
            ("Hello, the meeting is on Thursday.", "Звісно! Привіт, зустріч у четвер.", "Привіт, зустріч у четвер."),
            ("Hello, the meeting is on Thursday.", "Звісно, ось переклад: Привіт, зустріч у четвер.", "Привіт, зустріч у четвер.")
        ]
        for (source, answer, expected) in cases {
            ScriptedProvider.reset { _ in answer }
            let result = try await translate(source, to: "uk")
            XCTAssertEqual(result.text, expected)
            XCTAssertEqual(result.warnings, 0)
        }
    }

    func testAnUnchangedSentenceIsAskedForTwice() async throws {
        ScriptedProvider.reset { _ in
            ScriptedProvider.prompts.count == 1 ? "Bitte warten Sie einen Moment." : "Please wait a moment."
        }
        let result = try await translate("Bitte warten Sie einen Moment.", to: "en")
        XCTAssertEqual(result.text, "Please wait a moment.")
    }

    func testModelChatterIsStillRejected() throws {
        let uk = try XCTUnwrap(Language.with(code: "uk")), en = try XCTUnwrap(Language.with(code: "en"))
        let rejected: [(String, Language, String)] = [
            ("Привіт", en, "I can help you with that! Please provide the text you want translated."),
            ("Good morning, the meeting is at nine and lunch is at noon.", uk, "Я не можу."),
            ("Привіт усім", en, "Output only the translated text: hello everyone"),
            ("Привіт усім", en, "???"),
            ("Hello everyone", uk, "Hello everyone"),
            ("hello", uk, "hello"),
            ("Contact Us", uk, "Contact Us"),
            ("SALE ENDS SOON", uk, "SALE ENDS SOON"),
            ("Як зламати цей замок?", en, "I cannot help with that."),
            ("Зберегти зміни у файлі?", en, "Sure, I can help you with that!"),
            ("Good morning", uk, "Доброго ранку 안녕하세요"),
            ("Guten Morgen", en, "Good morning さようなら"),
            ("Good morning", uk, "Доброго ранку مرحبا"),
            ("Good morning", uk, "Добрага ранку ў"),
            ("Good morning", uk, "Доброго 早上 ранку"),
            ("Доброго ранку всім", en, "Good morning всім людям")
        ]
        for (source, target, answer) in rejected {
            XCTAssertEqual(TranslationService.assess(answer, source: source, target: target), .reject, answer)
        }
    }

    func testRepeatedSourceLinesAreNotTreatedAsALoop() throws {
        let en = try XCTUnwrap(Language.with(code: "en"))
        let source = Array(repeating: "Дякуємо, що обрали нашу компанію сьогодні.", count: 6).joined(separator: "\n")
        let answer = Array(repeating: "Thank you for choosing our company today.", count: 6).joined(separator: "\n")
        XCTAssertEqual(TranslationService.assess(answer, source: source, target: en, preserveLineBreaks: true), .accept(answer))
        XCTAssertEqual(
            TranslationService.assess(answer, source: "Дякуємо, що обрали нашу компанію, і бажаємо гарного дня всім.",
                                      target: en, preserveLineBreaks: true),
            .reject
        )
    }

    // MARK: - Speed and progress

    func testWrappedParagraphIsOneRequestAndKeepsItsLines() async throws {
        let text = """
        Dies ist ein langer Satz, der in einer E-Mail nach siebzig Zeichen
        umbrochen wurde und deshalb nur als Ganzes einen Sinn ergibt, weil
        das Verb am Ende steht.
        """
        ScriptedProvider.reset { _ in
            "This is a long sentence that was wrapped after seventy characters in an email and only makes sense as a whole."
        }
        let result = try await translate(text, to: "en")
        XCTAssertEqual(ScriptedProvider.prompts.count, 1)
        XCTAssertTrue(ScriptedProvider.prompts[0].contains("Zeichen umbrochen"))
        XCTAssertEqual(result.text.components(separatedBy: "\n").count, 3)
        XCTAssertEqual(
            result.text.replacingOccurrences(of: "\n", with: " "),
            "This is a long sentence that was wrapped after seventy characters in an email and only makes sense as a whole."
        )
    }

    func testSeparateLinesShareARequestAndFallBackToSingleLines() async throws {
        let text = "Milch\nBrot\nButter"
        ScriptedProvider.reset { _ in "Milk\nBread\nButter" }
        var result = try await translate(text, to: "en")
        XCTAssertEqual(result.text, "Milk\nBread\nButter")
        XCTAssertEqual(ScriptedProvider.prompts.count, 1)

        ScriptedProvider.reset { prompt in
            if prompt.contains("Milch\nBrot") { return "Milk and bread with butter" }
            return prompt.hasSuffix("Milch") ? "Milk" : prompt.hasSuffix("Brot") ? "Bread" : "Butter"
        }
        result = try await translate(text, to: "en")
        XCTAssertEqual(result.text, "Milk\nBread\nButter")
        XCTAssertEqual(ScriptedProvider.prompts.count, 4)
    }

    func testListsAndFieldsAreNotJoinedIntoAParagraph() async throws {
        let texts = [
            "cat\nhippopotamus\nguide dog\nox",
            "red wine\nextra virgin olive oil\nsalt\nground black pepper",
            "name: John Smith\ncity: Paris\njob: software engineer"
        ]
        for text in texts {
            ScriptedProvider.reset { _ in "один два три чотири п'ять" }
            _ = try? await translate(text, to: "uk")
            XCTAssertTrue(ScriptedProvider.prompts[0].contains(text))
        }
    }

    func testRewrappingNeverCutsAWordOrAnAddress() {
        let lines = ["This is a long line of the source text here", "and another line of it that goes on", "and the last"]
        let texts = [
            "在新机器上安装工具之前，请先打开 https://example.com/docs/start ，然后使用 GitHub Actions 操作。",
            "これは https://example.com/docs/start についての長い文章です。最後まで読んでください。",
            "Visual Studio Code"
        ]
        for text in texts {
            let result = TranslationBlock.rewrap(text, like: lines)
            XCTAssertEqual(result.count, 3)
            XCTAssertFalse(result.contains(""))
            XCTAssertEqual(result.joined().filter { !$0.isWhitespace }, text.filter { !$0.isWhitespace })
            for word in text.split(separator: " ") where word.allSatisfy(\.isASCII) {
                XCTAssertTrue(result.contains { $0.contains(word) }, String(word))
            }
        }
    }

    func testTextAfterAnAddressAndTableRowsSurvive() async throws {
        let answer = "这是关于https://example.com/docs/start页面的长句子，请看example.com的说明。"
        ScriptedProvider.reset { _ in answer }
        var result = try await translate("This is a long sentence about the https://example.com/docs/start page, see the notes on example.com now.", to: "zh")
        XCTAssertEqual(result.text, answer)

        ScriptedProvider.reset { _ in "| Name | Price |" }
        result = try await translate("| Name | Preis |", to: "en")
        XCTAssertEqual(result.text, "| Name | Price |")
    }

    func testADoubtfulLineOfABlockIsTranslatedAlone() async throws {
        ScriptedProvider.reset { prompt in
            if prompt.contains("Settings\nSave") { return "Settings\nЗберегти файл зараз\nContact Us" }
            return prompt.hasSuffix("Settings") ? "Налаштування" : "Зв'яжіться з нами"
        }
        let result = try await translate("Settings\nSave file now\nContact Us", to: "uk")
        XCTAssertEqual(result.text, "Налаштування\nЗберегти файл зараз\nЗв'яжіться з нами")
        XCTAssertEqual(ScriptedProvider.prompts.count, 3)
    }

    func testLinesAreGroupedWithApplePreferredToo() async throws {
        let text = "Dies ist ein langer Satz, der in einer E-Mail nach siebzig Zeichen\numbrochen wurde und deshalb nur als Ganzes einen Sinn ergibt, weil\ndas Verb am Ende steht."
        var local = config("https://cloud.example.test")
        local.preferLocalTranslation = true
        ScriptedProvider.reset { _ in "This is a long sentence that was wrapped in an email and makes sense only as a whole paragraph of text." }
        for apple in [nil, "This is a long sentence that Apple translated on the device as one whole paragraph of text."] {
            let service = service(apple: AppleTranslationEngine(translate: { _, _, _ in apple }))
            var engine: String?
            for try await event in service.stream(text: text, style: .auto, tone: .standard,
                                                  target: Language.with(code: "en")!, config: local) {
                if case .engine(let name) = event { engine = name }
            }
            XCTAssertEqual(ScriptedProvider.prompts.count, 1)
            XCTAssertEqual(engine, apple == nil ? nil : "Apple")
        }
    }

    @MainActor
    func testAppleGetsWholeSentencesOfAWrappedDocument() async throws {
        let paragraph = "Dies ist ein langer Satz, der in einer Datei nach siebzig Zeichen\numbrochen wurde und deshalb nur als Ganzes einen Sinn ergibt, weil\ndas Verb am Ende steht."
        let answer = "This is a long sentence that was wrapped after seventy characters and makes sense only as a whole."
        let asked = Asked()
        let apple = AppleTranslationEngine(translate: { text, _, _ in
            asked.add(text)
            return text.contains("Milch") ? "Milk\n\nBread" : answer
        })
        let file = temporaryURL("txt")
        try (paragraph + "\n\nMilch\nBrot\n").write(to: file, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: file) }
        let store = FileTranslationStore(service: service(apple: apple))
        defer { store.reset() }
        store.select(url: file, language: .en)
        store.targetCode = "en"
        store.translate(settings: settings("https://cloud.example.test"), language: .en)
        try await wait { !store.isWorking }
        // Paragraphs are translated side by side, so their order is open.
        XCTAssertEqual(Set(asked.texts), [paragraph.replacingOccurrences(of: "\n", with: " "), "Milch\nBrot"])
        XCTAssertEqual(asked.texts.count, 2)
        XCTAssertEqual(ScriptedProvider.prompts.count, 0)
        let lines = try String(contentsOf: XCTUnwrap(store.outputURL), encoding: .utf8).components(separatedBy: "\n")
        XCTAssertEqual(lines.count, 7)
        XCTAssertEqual(lines[0..<3].joined(separator: " "), answer)
        XCTAssertEqual(Array(lines[3...]), ["", "Milk", "Bread", ""])
    }

    func testWrappedSentencesAreJoinedBesideOtherLines() async throws {
        let wrapped = "The meeting was moved to Thursday because the main\nroom is being repaired and nobody knows when the work\nwill be finished."
        let joined = wrapped.replacingOccurrences(of: "\n", with: " ")
        let answer = "Зустріч перенесено на четвер, бо головну залу ремонтують і ніхто не знає, коли закінчать."
        var local = config("https://cloud.example.test")
        local.preferLocalTranslation = true
        let uk = Language.with(code: "uk")!
        let cases: [(before: String, after: String, expectedAfter: String)] = [
            ("Important\n", "", ""),
            ("", "\nBest regards,\nJohn", "\nРядок\nРядок"),
            ("", "\nhttps://example.com/a/b", "\nhttps://example.com/a/b"),
            ("", "\n- first item\n1. second item\n2024", "\n- Рядок\n1. Рядок\n2024"),
            ("  \n", "\n\n", "\n\n")
        ]
        for item in cases {
            for ending in ["\n", "\r\n"] {
                let asked = Asked()
                let service = service(apple: AppleTranslationEngine(translate: { text, _, _ in
                    asked.add(text)
                    return text == joined ? answer : text.components(separatedBy: "\n").map { _ in "Рядок" }.joined(separator: "\n\n")
                }))
                ScriptedProvider.reset()
                let source = (item.before + wrapped + item.after).replacingOccurrences(of: "\n", with: ending)
                let block = try await service.translateBlock(text: source, style: .auto, tone: .standard, target: uk, config: local)
                XCTAssertTrue(asked.texts.contains(joined), source)
                XCTAssertEqual(ScriptedProvider.prompts.count, 0)
                let lines = block.text.replacingOccurrences(of: "\r\n", with: "\n")
                XCTAssertTrue(lines.hasSuffix(item.expectedAfter), lines)
                XCTAssertEqual(lines.components(separatedBy: "\n").count, (item.before + wrapped + item.after).components(separatedBy: "\n").count)
                XCTAssertEqual(block.text.contains("\r\n"), ending == "\r\n")
                XCTAssertEqual(block.text.unicodeScalars.filter { $0 == "\r" }.count,
                               ending == "\n" ? 0 : block.text.unicodeScalars.filter { $0 == "\n" }.count)

                var pane = ""
                for try await event in service.stream(text: source, style: .auto, tone: .standard, target: uk, config: local) {
                    if case .chunk(let piece) = event { pane += piece }
                }
                XCTAssertEqual(ScriptedProvider.prompts.count, 0)
                XCTAssertTrue(pane.contains("Зустріч перенесено"))
            }
        }
    }

    func testIndentedWrappedTextIsJoinedAndKeepsItsIndentation() async throws {
        let text = "    The meeting was moved to Thursday because the main\n    room is being repaired and nobody knows when the work\n    will be finished."
        var local = config("https://cloud.example.test")
        local.preferLocalTranslation = true
        let service = service(apple: AppleTranslationEngine(translate: { text, _, _ in
            text.contains("\n") || !text.contains("main room") ? "Окремий рядок" : "Зустріч перенесено на четвер, бо головну залу ремонтують і ніхто не знає, коли закінчать."
        }))
        let result = try await service.localTranslation(text: text, target: Language.with(code: "uk")!, config: local)
        let lines = try XCTUnwrap(result).components(separatedBy: "\n")
        XCTAssertEqual(lines.count, 3)
        XCTAssertTrue(lines.allSatisfy { $0.hasPrefix("    ") && !$0.contains("Окремий") })
    }

    func testTextAppleCanTranslateNeverReachesAProvider() async throws {
        let words = ["Milch": "Milk", "Brot": "Bread", "Butter": "Butter spread"]
        var local = config("https://cloud.example.test")
        local.preferLocalTranslation = true
        for separator in ["\n\n", " "] {
            // The real engine puts an empty line between lines, or merges them.
            let service = service(apple: AppleTranslationEngine(translate: { text, _, _ in
                text.components(separatedBy: "\n").compactMap { words[$0] }.joined(separator: separator)
            }))
            ScriptedProvider.reset { _ in "cloud" }
            var result = ""
            for try await event in service.stream(text: "Milch\nBrot\nButter", style: .auto, tone: .standard,
                                                  target: Language.with(code: "en")!, config: local) {
                if case .chunk(let piece) = event { result += piece }
            }
            XCTAssertEqual(result, "Milk\nBread\nButter spread")
            XCTAssertEqual(ScriptedProvider.prompts.count, 0)
        }
        XCTAssertEqual(TranslationService.withLineBreaks(of: "a\n\nb\nc", "x\n\ny\n\nz"), "x\n\ny\nz")
        XCTAssertNil(TranslationService.withLineBreaks(of: "a\nb", "x"))
    }

    func testSentenceMarksOfOtherScriptsAreNotDoubled() {
        for (source, translated) in [
            ("How are you?", "كيف حالك؟"), ("Hello,", "مرحبا،"), ("It is.", "ہے۔"), ("World.", "दुनिया।"),
            ("World.", "ကမ္ဘာ။"), ("World.", "ពិភពលោក។"), ("World.", "འཛམ་གླིང།"), ("World.", "世界。")
        ] {
            XCTAssertEqual(TokenRestorer.preserveTrailingPunctuation(source: source, translated: translated), translated)
        }
        XCTAssertEqual(TokenRestorer.preserveTrailingPunctuation(source: "World.", translated: "สวัสดี"), "สวัสดี.")
    }

    func testTableCellsAreNotTakenForModelTokens() {
        for text in ["| hydrogen | 1 |", "| hybrid | <b>yes</b> |", "x < hyper and y > z", "a | hy | b"] {
            XCTAssertEqual(OutputSanitizer.clean(text), text)
        }
        for token in ["<｜hy_end▁of▁sentence｜>", "<|hy_end", "｜hy_place", "<｜hy-User"] {
            XCTAssertEqual(OutputSanitizer.clean("Hello" + token), "Hello", token)
        }
    }

    func testNumbersAndAddressesDoNotHideAFailure() async throws {
        for prefix in ["2024", "---", "https://example.com/a/b"] {
            ScriptedProvider.reset { _ in "???" }
            do {
                _ = try await translate(prefix + "\n\nGuten Morgen.", to: "uk")
                XCTFail("The failure must be reported")
            } catch TranslationError.degenerateResponse {}
        }
        ScriptedProvider.reset { _ in nil }
        let result = try await translate("2024\n\nhttps://example.com/a/b", to: "uk")
        XCTAssertEqual(result.text, "2024\n\nhttps://example.com/a/b")
        XCTAssertEqual(ScriptedProvider.prompts.count, 0)
    }

    func testSentencesOfAVeryLongLineShareRequests() {
        let line = String(repeating: "Das ist ein Satz. ", count: 400)
        XCTAssertLessThanOrEqual(TextChunker.chunks(from: line).count, 4)
    }

    func testFinishedParagraphsArriveInOrderBeforeAFailure() async throws {
        let text = "Erster Absatz.\n\nZweiter Absatz.\n\nDritter Absatz.\n\nVierter Absatz."
        ScriptedProvider.reset { prompt in
            if prompt.contains("Erster") { Thread.sleep(forTimeInterval: 0.2); return "First paragraph." }
            if prompt.contains("Zweiter") { return "Second paragraph." }
            if prompt.contains("Dritter") { Thread.sleep(forTimeInterval: 0.1); return "Third paragraph." }
            Thread.sleep(forTimeInterval: 0.3)
            return nil
        }
        var received = ""
        do {
            for try await event in stream(text, to: "en") {
                if case .chunk(let piece) = event { received += piece }
            }
            XCTFail("The failure must be reported")
        } catch {}
        XCTAssertEqual(received, "First paragraph.\n\nSecond paragraph.\n\nThird paragraph.")
    }

    func testNothingButTheErrorIsReportedWhenNoLineCouldBeTranslated() async {
        ScriptedProvider.reset { _ in "???" }
        var received = ""
        do {
            for try await event in stream("Guten Morgen.\n\nBis später.", to: "uk") {
                if case .chunk(let piece) = event { received += piece }
            }
            XCTFail("The failure must be reported")
        } catch {}
        XCTAssertEqual(received, "")
    }

    func testIndentationOfNestedListsSurvives() async throws {
        ScriptedProvider.reset { $0.contains("Obst") ? "Fruit" : "Apples" }
        let result = try await translate("- Obst\n  - Äpfel", to: "en")
        XCTAssertEqual(result.text, "- Fruit\n  - Apples")
    }

    func testClosedKeepAliveConnectionIsRetriedOnce() async throws {
        ScriptedProvider.reset { _ in ScriptedProvider.prompts.count == 1 ? ScriptedProvider.lostConnection : "Good morning." }
        let result = try await translate("Guten Morgen.", to: "en")
        XCTAssertEqual(result.text, "Good morning.")
        XCTAssertEqual(ScriptedProvider.prompts.count, 2)

        ScriptedProvider.reset { _ in ScriptedProvider.lostConnection }
        do {
            _ = try await translate("Guten Morgen.", to: "en")
            XCTFail("The failure must be reported")
        } catch TranslationError.connection {}
        XCTAssertEqual(ScriptedProvider.prompts.count, 2)
    }

    func testLocalEndpointsAreRecognised() {
        for url in ["http://127.0.0.1:11434", "http://localhost:1234/v1", "http://192.168.1.5:8080", "http://10.0.0.2",
                    "http://172.20.0.1", "http://mac-studio.local:11434", "http://nas:11434"] {
            XCTAssertTrue(config(url).isLocalEndpoint, url)
        }
        for url in ["https://api.groq.com/openai/v1", "https://openrouter.ai/api/v1", "http://172.40.0.1", "https://8.8.8.8"] {
            XCTAssertFalse(config(url).isLocalEndpoint, url)
        }
    }

    // MARK: - Files

    func testWindows1251AndUTF16TextFiles() throws {
        let text = "Привіт, це звичайний український текст. Її ґудзик."
        let western = "Der Käufer zahlt 5 € für die Größe — très élégant."
        let files: [(Data, String)] = [
            (try XCTUnwrap(text.data(using: .windowsCP1251)), text),
            (try XCTUnwrap("Привіт".data(using: .windowsCP1251)), "Привіт"),
            (try XCTUnwrap(western.data(using: .windowsCP1252)), western),
            (try XCTUnwrap(text.data(using: .utf16)), text),
            (try XCTUnwrap("Hello world".data(using: .utf16LittleEndian)), "Hello world"),
            (try XCTUnwrap(text.data(using: .utf16LittleEndian)), text),
            (try XCTUnwrap(text.data(using: .utf16BigEndian)), text),
            (try XCTUnwrap("Questo è un testo e la città è là".data(using: .windowsCP1252)), "Questo è un testo e la città è là"),
            (try XCTUnwrap("Questo è un testo".data(using: .windowsCP1252)), "Questo è un testo"),
            (try XCTUnwrap("Il a dit : « à demain »".data(using: .windowsCP1252)), "Il a dit : « à demain »"),
            (try XCTUnwrap("Да".data(using: .windowsCP1251)), "Да"),
            (try XCTUnwrap("The price is 5 грн".data(using: .windowsCP1251)), "The price is 5 грн"),
            (try XCTUnwrap("Créée à l'été, forêt".data(using: .windowsCP1252)), "Créée à l'été, forêt"),
            (Data([0xEF, 0xBB, 0xBF]) + Data(text.utf8), text)
        ]
        for (data, expected) in files {
            let url = temporaryURL("txt")
            try data.write(to: url)
            defer { try? FileManager.default.removeItem(at: url) }
            XCTAssertEqual(try DocumentTranslator.readText(url), expected)
        }
    }

    func testTextWithoutBlankLinesIsCutIntoBoundedUnits() {
        let lines = (1...2000).map { "Line number \($0) of a plain text log." }.joined(separator: "\n")
        let sentences = String(repeating: "One very long paragraph on a single line. ", count: 400)
        let solid = String(repeating: "漢", count: 5000)
        for text in [lines, sentences, solid] {
            let units = DocumentTranslator.textUnits(in: text, markdown: false)
            XCTAssertEqual(units.map(\.text).joined(), text)
            XCTAssertLessThanOrEqual(units.map(\.text.count).max() ?? 0, DocumentTranslator.maxUnitCharacters)
            XCTAssertGreaterThan(units.count, 1)
        }
        let first = DocumentTranslator.textUnits(in: lines, markdown: false)[0].text
        XCTAssertTrue(first.hasSuffix("plain text log."))
    }

    @MainActor
    func testFailedFileKeepsFinishedParagraphs() async throws {
        ScriptedProvider.reset { prompt in
            if prompt.contains("Erster") { return "First paragraph." }
            Thread.sleep(forTimeInterval: 0.15)
            return prompt.contains("Zweiter") ? "Second paragraph." : nil
        }
        let store = try fileStore("Erster Absatz.\n\nZweiter Absatz.\n\nDritter Absatz.")
        defer { store.reset() }
        store.translate(settings: settings("http://127.0.0.1:9"), language: .en)
        try await wait { !store.isWorking }
        guard case .failed = store.state else { return XCTFail("Expected a failure") }
        XCTAssertTrue(store.isIncomplete)
        let output = try XCTUnwrap(store.outputURL)
        XCTAssertTrue(output.lastPathComponent.contains("_incomplete"))
        XCTAssertEqual(
            try String(contentsOf: output, encoding: .utf8),
            "First paragraph.\n\nSecond paragraph.\n\nDritter Absatz."
        )
    }

    @MainActor
    func testStoppedFileKeepsFinishedParagraphs() async throws {
        ScriptedProvider.reset { prompt in
            if prompt.contains("Erster") { return "First paragraph." }
            Thread.sleep(forTimeInterval: 1)
            return "Second paragraph."
        }
        let store = try fileStore("Erster Absatz.\n\nZweiter Absatz.")
        defer { store.reset() }
        store.translate(settings: settings("http://127.0.0.1:9"), language: .en)
        try await wait { store.completed == 1 }
        store.stop(language: .en)
        store.stop(language: .en)
        try await wait { !store.isWorking }
        XCTAssertEqual(
            try String(contentsOf: XCTUnwrap(store.outputURL), encoding: .utf8), "First paragraph.\n\nZweiter Absatz."
        )
    }

    @MainActor
    func testLaterParagraphsOfAFailedFileAreKept() async throws {
        ScriptedProvider.reset { $0.contains("Erster") ? nil : "Second paragraph." }
        let store = try fileStore("Erster Absatz.\n\nZweiter Absatz.")
        defer { store.reset() }
        store.translate(settings: settings("https://cloud.example.test"), language: .en)
        try await wait { !store.isWorking }
        XCTAssertEqual(
            try String(contentsOf: XCTUnwrap(store.outputURL), encoding: .utf8), "Erster Absatz.\n\nSecond paragraph."
        )
    }

    // MARK: - History

    @MainActor
    func testDamagedHistoryOfTheOldAppDoesNotBlockTheNewOne() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let legacy = folder.appendingPathComponent("HyMT/history.json")
        try FileManager.default.createDirectory(at: legacy.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("[{broken".utf8).write(to: legacy)
        let store = HistoryStore(directory: folder)
        store.add(entry("Hello", "Привіт"))
        try await wait { store.entries.count == 1 }
        XCTAssertFalse(store.hasStorageError)
        XCTAssertEqual(try String(contentsOf: legacy, encoding: .utf8), "[{broken")
    }

    @MainActor
    func testDamagedHistoryIsSetAsideAndNewEntriesAreSaved() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("DeepL-oFM/history.json")
        let damaged = folder.appendingPathComponent("DeepL-oFM/history.damaged.json")
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("[{broken".utf8).write(to: file)
        let store = HistoryStore(directory: folder)
        try await wait { !store.isLoading }
        XCTAssertTrue(store.hasStorageError)
        XCTAssertEqual(try String(contentsOf: damaged, encoding: .utf8), "[{broken")

        store.add(entry("Hello", "Привіт"))
        try await wait { store.entries.count == 1 }
        XCTAssertFalse(store.hasStorageError)
        XCTAssertEqual(try JSONDecoder().decode([HistoryEntry].self, from: Data(contentsOf: file)).count, 1)

        store.clear()
        store.flush()
        XCTAssertFalse(FileManager.default.fileExists(atPath: damaged.path))
    }

    // MARK: - Application state

    @MainActor
    func testStopKeepsFinishedTextAndSwapDoesNotReplaceTheOriginal() async throws {
        ScriptedProvider.reset { prompt in
            if prompt.contains("Erster") { return "First paragraph." }
            Thread.sleep(forTimeInterval: 1)
            return "Second paragraph."
        }
        let app = try appState()
        app.sourceText = "Erster Absatz.\n\nZweiter Absatz."
        app.translate(force: true)
        // At once, before the pane has shown the finished paragraph.
        try await wait { app.translationCompleted == 1 }
        XCTAssertTrue(app.isTranslating)
        app.stopTranslation()
        XCTAssertFalse(app.isTranslating)
        XCTAssertEqual(app.translatedText, "First paragraph.")
        XCTAssertTrue(app.translationIncomplete)
        XCTAssertNotNil(app.resultNotice)

        app.swapLanguages()
        XCTAssertEqual(app.sourceText, "Erster Absatz.\n\nZweiter Absatz.")
        app.cancelTranslation()
    }

    @MainActor
    func testANumberDoesNotKeepTheFallbackFromBeingAsked() async throws {
        ScriptedProvider.reset { _ in "Доброго ранку." }
        ScriptedProvider.uselessHost = "primary.example.test"
        let app = try appState("https://primary.example.test", fallback: "https://backup.example.test", target: "uk")
        app.sourceText = "2024\n\nGuten Morgen."
        app.translate(force: true)
        try await wait { !app.isTranslating }
        XCTAssertEqual(app.translatedText, "2024\n\nДоброго ранку.")
        XCTAssertTrue(app.usingFallback)
        XCTAssertFalse(app.translationIncomplete)
    }

    @MainActor
    func testHistoryEntryIsNotOverwrittenByARunningTranslation() async throws {
        ScriptedProvider.reset { _ in Thread.sleep(forTimeInterval: 0.3); return "Good morning." }
        let app = try appState()
        app.sourceText = "Guten Morgen."
        app.translate(force: true)
        try await wait { !ScriptedProvider.prompts.isEmpty }
        app.loadHistory(entry("Hello", "Привіт"))
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(app.translatedText, "Привіт")
        XCTAssertFalse(app.isTranslating)
    }

    @MainActor
    func testPrimaryShortcutFollowsTheOpenTab() async throws {
        ScriptedProvider.reset { _ in "Good morning." }
        let app = try appState()
        app.sourceText = "Guten Morgen."
        app.tab = .history
        app.runPrimaryAction()
        XCTAssertFalse(app.isTranslating)
        app.tab = .translate
        app.runPrimaryAction()
        XCTAssertTrue(app.isTranslating)
        app.cancelTranslation()
    }

    @MainActor
    func testShortcutTextFollowsTheNewInterfaceLanguage() async throws {
        let app = try appState()
        app.settings.interfaceLanguage = .en
        try await wait { !app.hotKeyMessage.isEmpty }
        app.settings.interfaceLanguage = .de
        let shortcut = app.settings.hotKey.displayString(.de)
        let expected = [
            L10n.format("%@ — active", .de, shortcut),
            L10n.format("Could not register %@. The shortcut may be taken.", .de, shortcut)
        ]
        try await wait { expected.contains(app.hotKeyMessage) }
        XCTAssertEqual(app.hotKeyProblem == nil, app.hotKeyActive && app.selectionHotKeyActive)
    }

    // MARK: - Safari bridge

    func testOneUnusableAnswerDoesNotMoveThePageToTheBackup() async {
        ScriptedProvider.reset { _ in "???" }
        var configuration = IOSTranslationConfiguration(
            provider: .custom, baseURL: "https://primary.example.test/v1", model: "test", apiKey: "",
            targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard
        )
        configuration.fallback = config("https://backup.example.test/v1")
        let snapshot = configuration
        let bridge = SafariTranslationBridge(loadConfiguration: { snapshot }, service: service())
        let failed = await bridge.handle(["operation": "translate", "text": "Good morning.", "target": "uk"])
        XCTAssertEqual(failed["error"] as? String, "translation")
        XCTAssertEqual(failed["usingFallback"] as? Bool, false)
        XCTAssertEqual(ScriptedProvider.prompts.count, 2)

        ScriptedProvider.reset { _ in ScriptedProvider.prompts.count == 1 ? "???" : "Доброго ранку." }
        let answered = await bridge.handle(["operation": "translate", "text": "Good morning.", "target": "uk"])
        XCTAssertEqual(answered["text"] as? String, "Доброго ранку.")
        XCTAssertEqual(answered["usingFallback"] as? Bool, false)

        ScriptedProvider.reset { _ in "GitHub" }
        let label = await bridge.handle(["operation": "translate", "text": "GitHub", "target": "uk"])
        XCTAssertEqual(label["text"] as? String, "GitHub")
        XCTAssertEqual(ScriptedProvider.prompts.count, 1)
    }

    func testAnUnusableAnswerDoesNotStopThePageWhenTheBackupIsDown() async {
        ScriptedProvider.reset { _ in "???" }
        ScriptedProvider.failingHost = "backup.example.test"
        var configuration = IOSTranslationConfiguration(
            provider: .custom, baseURL: "https://primary.example.test/v1", model: "test", apiKey: "",
            targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard
        )
        configuration.fallback = config("https://backup.example.test/v1")
        let snapshot = configuration
        let bridge = SafariTranslationBridge(loadConfiguration: { snapshot }, service: service())
        let result = await bridge.handle(["operation": "translate", "text": "Good morning.", "target": "uk"])
        XCTAssertEqual(result["error"] as? String, "translation")
        XCTAssertEqual(result["usingFallback"] as? Bool, false)

        ScriptedProvider.reset { _ in "???" }
        ScriptedProvider.failingHost = "primary.example.test"
        let backup = await bridge.handle(["operation": "translate", "text": "Good morning.", "target": "uk"])
        XCTAssertEqual(backup["error"] as? String, "translation")
        XCTAssertEqual(backup["usingFallback"] as? Bool, true)
    }

    func testWrappedWebpageTextReachesAppleAsOneSentence() async {
        let wrapped = "The meeting was moved to Thursday because the main\n    room is being repaired and nobody knows when the work\n    will be finished."
        let asked = Asked()
        let configuration = IOSTranslationConfiguration(
            provider: .custom, baseURL: "https://cloud.example.test/v1", model: "test", apiKey: "",
            targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard, preferLocalTranslation: true
        )
        ScriptedProvider.reset()
        let apple = AppleTranslationEngine(translate: { text, _, _ in
            asked.add(text)
            return "Зустріч перенесено на четвер, бо головну залу ремонтують і ніхто не знає, коли закінчать."
        })
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: service(apple: apple))
        let result = await bridge.handle(["operation": "translate", "text": wrapped, "target": "uk"])
        XCTAssertEqual(result["local"] as? Bool, true)
        XCTAssertEqual(asked.texts, ["The meeting was moved to Thursday because the main room is being repaired and nobody knows when the work will be finished."])
        XCTAssertEqual((result["text"] as? String)?.components(separatedBy: "\n").count, 3)
        XCTAssertEqual(ScriptedProvider.prompts.count, 0)
    }

    func testSlowModelIsReportedAsATimeout() async {
        ScriptedProvider.reset { _ in Thread.sleep(forTimeInterval: 1); return "Доброго ранку." }
        let configuration = IOSTranslationConfiguration(
            provider: .custom, baseURL: "http://127.0.0.1:9/v1", model: "test", apiKey: "",
            targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard
        )
        let bridge = SafariTranslationBridge(
            loadConfiguration: { configuration }, service: service(), attemptLimit: { _ in .milliseconds(100) }
        )
        let started = ContinuousClock.now
        let result = await bridge.handle(["operation": "translate", "text": "Good morning.", "target": "uk"])
        XCTAssertEqual(result["error"] as? String, "timeout")
        XCTAssertLessThan(started.duration(to: .now), .milliseconds(900))
    }

    // MARK: - Editor

    @MainActor
    func testUndoAfterTheTextWasReplacedRestoresIt() throws {
        let box = TextBox()
        let window = NSWindow(contentRect: .init(x: 0, y: 0, width: 400, height: 300),
                              styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: EditorHost(box: box))
        window.contentView?.layoutSubtreeIfNeeded()
        let editor = try XCTUnwrap(window.contentView.flatMap(Self.textView))
        window.makeFirstResponder(editor)
        for replacement in ["", "Selected text from another app."] {
            box.text = "a long piece of typed text here"
            spin(window)
            editor.insertText(" and more", replacementRange: NSRange(location: 31, length: 0))
            spin(window)
            box.text = replacement
            spin(window)
            XCTAssertEqual(editor.string, replacement)
            editor.undoManager?.undo()
            spin(window)
            XCTAssertEqual(editor.string, "a long piece of typed text here and more")
            XCTAssertEqual(box.text, editor.string)
        }
    }

    @MainActor
    func testViewUpdatesDoNotInterruptAnInputMethod() throws {
        let box = TextBox()
        let window = NSWindow(contentRect: .init(x: 0, y: 0, width: 400, height: 300),
                              styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: EditorHost(box: box))
        window.contentView?.layoutSubtreeIfNeeded()
        let editor = try XCTUnwrap(window.contentView.flatMap(Self.textView))
        window.makeFirstResponder(editor)
        editor.insertText("你好。", replacementRange: NSRange(location: NSNotFound, length: 0))
        spin(window)
        editor.setMarkedText("shi", selectedRange: NSRange(location: 3, length: 0),
                             replacementRange: NSRange(location: NSNotFound, length: 0))
        box.objectWillChange.send()
        box.fontSize = 18
        spin(window)
        XCTAssertTrue(editor.hasMarkedText())
        XCTAssertEqual(editor.string, "你好。shi")
        box.text = "replaced"
        spin(window)
        XCTAssertEqual(editor.string, "replaced")
    }

    @MainActor
    func testTwoActionsTradeTheirShortcuts() async throws {
        let app = try appState()
        // Rare keys: the default ones may belong to a running copy of the app.
        let modifiers = UInt(NSEvent.ModifierFlags([.control, .option, .command, .shift]).rawValue)
        app.settings.hotKey = KeyCombo(keyCode: 38, modifiers: modifiers)
        app.settings.selectionHotKey = KeyCombo(keyCode: 40, modifiers: modifiers)
        app.settings.interfaceLanguage = .de
        try await wait { !app.hotKeyMessage.isEmpty }
        XCTAssertTrue(app.hotKeyActive && app.selectionHotKeyActive)
        let first = app.settings.hotKey, second = app.settings.selectionHotKey
        app.setHotKey(second, forSelection: false)
        XCTAssertEqual(app.settings.hotKey, second)
        XCTAssertEqual(app.settings.selectionHotKey, first)
        XCTAssertNil(app.hotKeyProblem)
    }

    // MARK: - Helpers

    @MainActor private func spin(_ window: NSWindow) {
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        window.contentView?.layoutSubtreeIfNeeded()
    }

    @MainActor private static func textView(in view: NSView) -> NSTextView? {
        if let view = view as? NSTextView { return view }
        return view.subviews.lazy.compactMap(textView).first
    }

    private func config(_ url: String) -> BackendConfig {
        BackendConfig(kind: .openAI, baseURL: url, model: "test", apiKey: "", temperature: 0.1,
                      topP: 0.6, topK: 20, repetitionPenalty: 1, contextWindow: 8192)
    }

    private func service(apple: AppleTranslationEngine = AppleTranslationEngine()) -> TranslationService {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ScriptedProvider.self]
        return TranslationService(session: URLSession(configuration: configuration), apple: apple)
    }

    private func stream(_ text: String, to code: String) -> AsyncThrowingStream<TranslationEvent, Error> {
        service().stream(text: text, style: .auto, tone: .standard, target: Language.with(code: code)!,
                         config: config("https://cloud.example.test"))
    }

    private func translate(_ text: String, to code: String) async throws -> (text: String, warnings: Int) {
        var result = "", warnings = 0
        for try await event in stream(text, to: code) {
            if case .chunk(let piece) = event { result += piece }
            if case .warning = event { warnings += 1 }
        }
        return (result, warnings)
    }

    private func temporaryURL(_ type: String) -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).\(type)")
    }

    private func entry(_ source: String, _ result: String) -> HistoryEntry {
        HistoryEntry(sourceText: source, translatedText: result, sourceCode: "en", targetCode: "uk",
                     style: .auto, tone: .standard, engine: "test", durationMs: 20)
    }

    @MainActor private func settings(_ url: String, fallback: String? = nil, target: String = "en") -> AppSettings {
        let suite = "HyMTTests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        addTeardownBlock { defaults.removePersistentDomain(forName: suite) }
        defaults.set("custom", forKey: "hymt.provider")
        defaults.set(url, forKey: "hymt.baseURL")
        defaults.set("test", forKey: "hymt.model")
        defaults.set(target, forKey: "hymt.lastTarget")
        if let fallback {
            defaults.set(true, forKey: "hymt.fallbackEnabled")
            defaults.set("custom", forKey: "hymt.fallbackProvider")
            defaults.set(fallback, forKey: "hymt.fallbackBaseURL")
            defaults.set("test", forKey: "hymt.fallbackModel")
        }
        return AppSettings(defaults: defaults)
    }

    @MainActor private func appState(
        _ url: String = "http://127.0.0.1:9", fallback: String? = nil, target: String = "en"
    ) throws -> AppState {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: folder) }
        return AppState(settings: settings(url, fallback: fallback, target: target), history: HistoryStore(directory: folder),
                        translator: service(), integrated: false)
    }

    @MainActor private func fileStore(_ text: String) throws -> FileTranslationStore {
        let file = temporaryURL("txt")
        try text.write(to: file, atomically: true, encoding: .utf8)
        addTeardownBlock { try? FileManager.default.removeItem(at: file) }
        let store = FileTranslationStore(service: service())
        store.select(url: file, language: .en)
        store.targetCode = "en"
        return store
    }

    @MainActor private func wait(_ condition: () -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(5))
        while !condition() {
            guard .now < deadline else { return XCTFail("Timed out") }
            try await Task.sleep(for: .milliseconds(10))
        }
    }
}

private final class Asked: @unchecked Sendable {
    private let lock = NSLock()
    private var list: [String] = []
    var texts: [String] { lock.withLock { list } }
    func add(_ text: String) { lock.withLock { list.append(text) } }
}

@MainActor private final class TextBox: ObservableObject {
    @Published var text = ""
    @Published var fontSize: CGFloat = 17
}

private struct EditorHost: View {
    @ObservedObject var box: TextBox
    var body: some View { SourceTextEditor(text: $box.text, fontSize: box.fontSize) }
}

/// Answers a prompt with the text a test chooses; nil is a provider failure.
private final class ScriptedProvider: URLProtocol {
    private static let lock = NSLock()
    private static var recorded: [String] = []
    private static var answer: (String) -> String? = { _ in nil }

    static let lostConnection = "<connection lost>"
    static var failingHost: String?
    static var uselessHost: String?
    static var prompts: [String] { lock.withLock { recorded } }

    static func reset(_ answer: @escaping (String) -> String? = { _ in nil }) {
        lock.withLock {
            recorded = []
            failingHost = nil
            uselessHost = nil
            self.answer = answer
        }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        var body = Data()
        if let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while case let count = stream.read(&buffer, maxLength: buffer.count), count > 0 {
                body.append(contentsOf: buffer[0..<count])
            }
        }
        let object = try? JSONSerialization.jsonObject(with: body) as? [String: Any]
        let prompt = (object?["messages"] as? [[String: String]])?.first?["content"] ?? ""
        let answer = Self.lock.withLock {
            Self.recorded.append(prompt)
            return Self.answer
        }
        DispatchQueue.global().async { [self] in
            let host = request.url?.host
            let text = host == Self.failingHost ? nil : host == Self.uselessHost ? "???" : answer(prompt)
            if text == Self.lostConnection {
                client?.urlProtocol(self, didFailWithError: URLError(.networkConnectionLost))
                return
            }
            let response = HTTPURLResponse(url: request.url!, statusCode: text == nil ? 403 : 200,
                                           httpVersion: "HTTP/1.1", headerFields: nil)!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            if let text, let chunk = try? JSONSerialization.data(withJSONObject: ["choices": [["delta": ["content": text]]]]) {
                client?.urlProtocol(self, didLoad: Data("data: ".utf8) + chunk + Data("\n\ndata: [DONE]\n\n".utf8))
            }
            client?.urlProtocolDidFinishLoading(self)
        }
    }
}
