import Foundation

@MainActor
final class TranslationModel: ObservableObject {
    @Published private(set) var engineTitle: String?
    @Published var sourceText = ""
    @Published var translatedText = ""
    private(set) var plainText = ""
    /// The translation for another app: everything the source had stays in place.
    /// Переклад для іншої програми: усе, що було в оригіналі, лишається на місці.
    private(set) var faithfulText = ""
    private(set) var renderedText = AttributedString()
    @Published private(set) var hasInput = false
    @Published var isTranslating = false
    /// Text left after Stop or an error; never recorded in history.
    /// Текст, що лишився після зупинки або помилки; в історію не потрапляє.
    @Published private(set) var isIncomplete = false
    @Published var completed = 0
    @Published var total = 0
    @Published var warningCount = 0
    @Published var errorMessage: String?
    @Published var detected: Language?
    @Published var durationMs: Int?
    @Published var tokensPerSecond: Double?

    private let service: TranslationService

    init(service: TranslationService = TranslationService()) { self.service = service }
    private var task: Task<Void, Never>?
    private var detectionTask: Task<Void, Never>?
    private var publishTask: Task<Void, Never>?
    private var buffer = ""
    private var bufferSource = ""

    func cancel() {
        task?.cancel()
        task = nil
        guard isTranslating else { return }
        isTranslating = false
        keepPartialResult()
    }

    private func keepPartialResult() {
        publishTask?.cancel()
        publishTask = nil
        guard !buffer.isEmpty else { return }
        show(buffer, Self.display(buffer, source: bufferSource))
        isIncomplete = true
        buffer = ""
    }

    /// At most about ten updates a second, however fast blocks arrive.
    /// Не більше приблизно десяти оновлень за секунду, хоч як швидко надходить текст.
    private func schedulePublish() {
        guard publishTask == nil else { return }
        publishTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(100))
            guard !Task.isCancelled, let self else { return }
            let text = buffer
            let display = await Self.makeDisplay(text, source: bufferSource)
            guard !Task.isCancelled else { return }
            show(text, display)
            publishTask = nil
            if buffer != text { schedulePublish() }
        }
    }

    private func show(_ text: String, _ display: Display) {
        plainText = display.plain
        faithfulText = display.faithful
        renderedText = display.rendered
        translatedText = text
    }

    func sourceDidChange(language: AppLanguage) {
        invalidateResult()
        hasInput = sourceText.contains { !$0.isWhitespace }
        detectionTask?.cancel()
        guard hasInput else {
            detected = nil
            return
        }
        let sample = String(sourceText.prefix(600))
        detectionTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(220))
            guard !Task.isCancelled else { return }
            self?.detected = Language.detect(sample, preferred: language)
        }
    }

    func invalidateResult() {
        buffer = ""
        cancel()
        publishTask?.cancel()
        publishTask = nil
        isIncomplete = false
        if !translatedText.isEmpty {
            translatedText = ""
            plainText = ""
            faithfulText = ""
            renderedText = AttributedString()
        }
        errorMessage = nil
        engineTitle = nil
        durationMs = nil
        completed = 0
        total = 0
        tokensPerSecond = nil
        warningCount = 0
    }

    func translate(
        configuration: IOSTranslationConfiguration,
        sourceCode: String,
        onSuccess: ((String, Int, String) -> Void)? = nil
    ) {
        let text = sourceText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        let language = configuration.interfaceLanguage
        invalidateResult()
        detectionTask?.cancel()

        isTranslating = true
        bufferSource = text
        let source = Language.with(code: sourceCode)
        detected = source ?? Language.detect(text, preferred: language)
        let detectedCode = detected?.code ?? Language.auto.code

        let target = configuration.target
        let style = configuration.style
        let tone = configuration.tone
        let config = configuration.backend
        let started = Date()

        task = Task { [weak self] in
            guard let self else { return }
            do {
                let stream = service.stream(
                    text: text,
                    style: style,
                    tone: tone,
                    target: target,
                    config: config,
                    sourceLanguage: source
                )
                for try await event in stream {
                    if Task.isCancelled { return }
                    switch event {
                    case .engine(let title):
                        self.engineTitle = title
                    case .chunk(let piece):
                        self.buffer += piece
                        self.schedulePublish()
                    case .stats(let speed):
                        self.tokensPerSecond = speed
                    case .progress(let done, let all):
                        self.completed = done
                        self.total = all
                    case .warning:
                        self.warningCount += 1
                    }
                }
                let text = self.buffer
                let display = await Self.makeDisplay(text, source: self.bufferSource)
                try Task.checkCancellation()
                self.publishTask?.cancel()
                self.publishTask = nil
                self.buffer = ""
                self.show(text, display)
                self.isTranslating = false
                let duration = Int(Date().timeIntervalSince(started) * 1000)
                self.durationMs = duration
                onSuccess?(text, duration, detectedCode)
                if self.warningCount > 0 {
                    self.errorMessage = L10n.format(
                        "Some lines could not be translated (%d); they are left in the source language.",
                        language,
                        self.warningCount
                    )
                }
            } catch {
                guard !Task.isCancelled else { return }
                self.isTranslating = false
                self.keepPartialResult()
                if error is CancellationError { return }
                self.errorMessage = (error as? TranslationError)?.message(language) ?? error.localizedDescription
            }
        }
    }

    private typealias Display = (plain: String, faithful: String, rendered: AttributedString)

    private nonisolated static func display(_ text: String, source: String) -> Display {
        (IOSMarkdown.plain(text), IOSMarkdown.faithful(text, source: source), IOSMarkdown.rendered(text))
    }

    private nonisolated static func makeDisplay(_ text: String, source: String) async -> Display {
        display(text, source: source)
    }

}
