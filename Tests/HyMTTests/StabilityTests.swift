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
            ("GitHub", "uk", "GitHub")
        ]
        for (source, target, answer) in cases {
            ScriptedProvider.reset { _ in answer }
            let result = try await translate(source, to: target)
            XCTAssertEqual(result.text, answer)
            XCTAssertEqual(result.warnings, 0, source)
            XCTAssertLessThanOrEqual(ScriptedProvider.prompts.count, 2, source)
        }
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
        try await wait { !store.isWorking }
        XCTAssertEqual(
            try String(contentsOf: XCTUnwrap(store.outputURL), encoding: .utf8), "First paragraph.\n\nZweiter Absatz."
        )
    }

    // MARK: - History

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
        try await wait { !app.translatedText.isEmpty }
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

    private func service() -> TranslationService {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ScriptedProvider.self]
        return TranslationService(session: URLSession(configuration: configuration))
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

    @MainActor private func settings(_ url: String) -> AppSettings {
        let suite = "HyMTTests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        addTeardownBlock { defaults.removePersistentDomain(forName: suite) }
        defaults.set("custom", forKey: "hymt.provider")
        defaults.set(url, forKey: "hymt.baseURL")
        defaults.set("test", forKey: "hymt.model")
        defaults.set("en", forKey: "hymt.lastTarget")
        return AppSettings(defaults: defaults)
    }

    @MainActor private func appState() throws -> AppState {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: folder) }
        return AppState(settings: settings("http://127.0.0.1:9"), history: HistoryStore(directory: folder),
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

@MainActor private final class TextBox: ObservableObject { @Published var text = "" }

private struct EditorHost: View {
    @ObservedObject var box: TextBox
    var body: some View { SourceTextEditor(text: $box.text) }
}

/// Answers a prompt with the text a test chooses; nil is a provider failure.
private final class ScriptedProvider: URLProtocol {
    private static let lock = NSLock()
    private static var recorded: [String] = []
    private static var answer: (String) -> String? = { _ in nil }

    static let lostConnection = "<connection lost>"
    static var prompts: [String] { lock.withLock { recorded } }

    static func reset(_ answer: @escaping (String) -> String? = { _ in nil }) {
        lock.withLock {
            recorded = []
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
            let text = answer(prompt)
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
