import AppKit
import Foundation
import Darwin

@MainActor
final class FileTranslationStore: ObservableObject {
    enum State: Equatable {
        case idle
        case working
        case finished
        case failed(String)
    }

    @Published var selectedURL: URL?
    @Published var kind: DocumentKind?
    @Published var sourceCode = Language.auto.code
    @Published private(set) var detectedSource: Language?
    @Published var targetCode: String
    @Published var state: State = .idle
    @Published var completed = 0
    @Published var total = 0
    @Published var warningCount = 0
    @Published var outputURL: URL?
    @Published var usingFallback = false
    @Published var fallbackLabel: String?
    @Published private(set) var saveError: String?
    @Published private(set) var isSaving = false
    @Published private(set) var isPreparingOutput = false
    /// The output holds only the paragraphs that were ready before an error or Stop.
    @Published private(set) var isIncomplete = false
    private(set) var formattedSize: String?

    private let service: TranslationService
    private var task: Task<Void, Never>?
    private var isSaved = false
    private var isStopping = false
    private var partial: PartialResult?

    private struct PartialResult {
        let document: OpenedDocument
        let units: [TranslationUnit]
        let target: Language
        var translated: [Int: String] = [:]

        /// Paragraphs that are not ready stay in the source language.
        var texts: [String] { units.indices.map { translated[$0] ?? units[$0].text } }
    }

    init(service: TranslationService = TranslationService()) {
        self.service = service
        targetCode = UserDefaults.standard.string(forKey: "hymt.lastTarget") ?? "en"
    }

    var percent: Int {
        guard total > 0 else { return 0 }
        return min(100, Int((Double(completed) / Double(total) * 100).rounded()))
    }

    var isWorking: Bool { state == .working }

    var fileName: String? { selectedURL?.lastPathComponent }

    var outputName: String? { outputURL?.lastPathComponent }

    func chooseFile(language: AppLanguage) {
        let panel = NSOpenPanel()
        panel.title = L10n.t("Translate file…", language)
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = DocumentTranslator.supportedContentTypes
        guard panel.runModal() == .OK, let url = panel.url else { return }
        replaceFile(with: url, language: language)
    }

    /// A new file from the panel or a drop: never throws away running work,
    /// and asks before an unsaved translation is lost.
    func replaceFile(with url: URL, language: AppLanguage) {
        guard !isWorking, !isSaving, mayDiscardOutput(language: language) else { return }
        select(url: url, language: language)
    }

    /// Asks before an unsaved translation disappears.
    func mayDiscardOutput(language: AppLanguage) -> Bool {
        guard outputURL != nil, !isSaved else { return true }
        let alert = NSAlert()
        alert.messageText = L10n.t("Discard the unsaved translation?", language)
        alert.addButton(withTitle: L10n.t("Discard", language))
        alert.addButton(withTitle: L10n.t("Cancel", language))
        return alert.runModal() == .alertFirstButtonReturn
    }

    func select(url: URL, language: AppLanguage) {
        guard !isSaving else { return }
        guard let kind = DocumentKind.from(url: url), !url.hasDirectoryPath else {
            state = .failed(L10n.t("This file type is not supported.", language))
            return
        }
        task?.cancel()
        removeTemporaryOutput()
        formattedSize = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize)
            .map { ByteCountFormatter.string(fromByteCount: Int64($0), countStyle: .file) }
        selectedURL = url
        self.kind = kind
        sourceCode = Language.auto.code
        detectedSource = nil
        outputURL = nil
        completed = 0
        total = 0
        warningCount = 0
        usingFallback = false
        fallbackLabel = nil
        state = .idle
    }

    func translate(settings: AppSettings, language: AppLanguage) {
        guard !isSaving, let url = selectedURL,
              let target = Language.with(code: targetCode) else { return }

        task?.cancel()
        removeTemporaryOutput()
        state = .working
        completed = 0
        total = 0
        warningCount = 0
        usingFallback = false
        fallbackLabel = nil

        let primary = settings.snapshot
        let fallback = settings.fallbackConfig.flatMap { primary.usesSameEndpoint(as: $0) ? nil : $0 }
        let primaryProvider = settings.provider
        let fallbackProvider = settings.fallbackProvider
        let fallbackModel = settings.fallbackModel
        let style = settings.lastStyle
        let tone = settings.lastTone
        let source = Language.with(code: sourceCode)
        detectedSource = nil

        task = Task { [weak self] in
            guard let self else { return }
            do {
                let (document, units) = try await Self.performFileWork {
                    let document = try DocumentTranslator.read(url: url)
                    return (document, Self.translationUnits(for: document))
                }
                try Task.checkCancellation()
                self.total = units.lazy.filter(\.needsTranslation).count
                if source == nil {
                    let sample = units.lazy.filter(\.needsTranslation).prefix(12)
                        .map { String($0.text.prefix(600)) }.joined(separator: "\n")
                    self.detectedSource = Language.detect(sample, preferred: language)
                }

                self.partial = PartialResult(document: document, units: units, target: target)
                var config = primary
                config.preferLocalTranslation = false
                var provider = primaryProvider
                var switched = false
                var nextGroqRequest: ContinuousClock.Instant?
                let clock = ContinuousClock()
                let pending = units.indices.filter { units[$0].needsTranslation }
                var position = 0

                @MainActor func finish(_ index: Int, _ text: String, warning: Bool) {
                    self.partial?.translated[index] = text
                    self.completed += 1
                    if warning { self.warningCount += 1 }
                }

                // Groq allows a request every two seconds; Apple needs no wait.
                @MainActor func waitForGroq() async throws {
                    guard provider == .groq else { return }
                    if let nextGroqRequest { try await clock.sleep(until: nextGroqRequest) }
                    nextGroqRequest = clock.now.advanced(by: .milliseconds(2_200))
                }

                while position < pending.count {
                    try Task.checkCancellation()
                    // Cloud services answer several requests at a time; a local
                    // model and Groq's per-minute limit do not allow that.
                    let width = config.isLocalEndpoint || provider == .groq ? 1 : 3
                    let batch = Array(pending[position..<min(position + width, pending.count)])
                    position += batch.count

                    if provider == .groq, let index = batch.first {
                        if let local = try await service.localTranslation(
                            text: units[index].text, style: style, tone: tone, target: target,
                            config: primary, sourceLanguage: source
                        ) {
                            finish(index, local, warning: false)
                            continue
                        }
                        try await waitForGroq()
                    }

                    let current = config
                    let retry = fallback == nil || switched
                    let service = self.service
                    let outcomes = await withTaskGroup(of: (Int, Result<(text: String, warning: Bool), Error>).self) { group in
                        for index in batch {
                            let text = units[index].text
                            group.addTask {
                                do {
                                    if let local = try await service.localTranslation(
                                        text: text, style: style, tone: tone, target: target,
                                        config: primary, sourceLanguage: source
                                    ) { return (index, .success((local, false))) }
                                    return (index, .success(try await service.translateBlock(
                                        text: text, style: style, tone: tone, target: target, config: current,
                                        retryRateLimit: retry, sourceLanguage: source
                                    )))
                                } catch { return (index, .failure(error)) }
                            }
                        }
                        var collected: [Int: Result<(text: String, warning: Bool), Error>] = [:]
                        for await (index, result) in group { collected[index] = result }
                        return collected
                    }
                    try Task.checkCancellation()

                    var failure: Error?
                    for index in batch {
                        switch outcomes[index] {
                        case .success(let translation):
                            finish(index, translation.text, warning: translation.warning)
                        case .failure(let error):
                            guard let fallback, !switched || current != fallback else {
                                if case TranslationError.degenerateResponse = error {
                                    finish(index, units[index].text, warning: true)
                                } else if failure == nil {
                                    failure = error
                                }
                                continue
                            }
                            if !switched {
                                switched = true
                                self.usingFallback = true
                                self.fallbackLabel = "\(fallbackProvider.title) · \(fallbackModel)"
                                config = fallback
                                provider = fallbackProvider
                            }
                            try await waitForGroq()
                            do {
                                let translation = try await service.translateBlock(
                                    text: units[index].text, style: style, tone: tone, target: target,
                                    config: fallback, sourceLanguage: source
                                )
                                finish(index, translation.text, warning: translation.warning)
                            } catch TranslationError.degenerateResponse {
                                finish(index, units[index].text, warning: true)
                            }
                        case nil: break
                        }
                        try Task.checkCancellation()
                    }
                    if let failure { throw failure }
                }
                let translatedUnits = self.partial?.texts ?? units.map(\.text)

                if self.total > 0, self.warningCount == self.total {
                    throw TranslationError.degenerateResponse
                }
                self.isPreparingOutput = true
                let prepared = translatedUnits
                let output = try await Self.performFileWork {
                    try Self.createOutput(document: document, translatedUnits: prepared, target: target)
                }
                if Task.isCancelled {
                    try? FileManager.default.removeItem(at: output.deletingLastPathComponent())
                    return
                }
                self.partial = nil
                self.isSaved = false
                self.outputURL = output
                self.isPreparingOutput = false
                self.state = .finished
            } catch {
                guard !Task.isCancelled, !(error is CancellationError) else { return }
                await self.preparePartialOutput()
                guard !Task.isCancelled else { return }
                self.isPreparingOutput = false
                if let error = error as? DocumentError {
                    self.state = .failed(error.message(language))
                } else if let error = error as? TranslationError {
                    self.state = .failed(error.message(language))
                } else {
                    self.state = .failed(L10n.t("The file could not be translated.", language))
                }
            }
        }
    }

    private struct TranslationUnit: Sendable {
        let text: String
        let needsTranslation: Bool
    }

    private nonisolated static func translationUnits(for document: OpenedDocument) -> [TranslationUnit] {
        switch document.kind {
        case .pdf, .docx:
            return document.paragraphs.map {
                TranslationUnit(text: $0, needsTranslation: !TokenRestorer.containsOnlyProtectedText($0))
            }
        case .text, .markdown:
            return DocumentTranslator.textUnits(in: document.text, markdown: document.kind == .markdown)
                .map { TranslationUnit(
                    text: $0.text, needsTranslation: $0.translate && !TokenRestorer.containsOnlyProtectedText($0.text)
                ) }
        }
    }

    private nonisolated static func performFileWork<T: Sendable>(
        _ work: @escaping @Sendable () throws -> T
    ) async throws -> T {
        let operation = Task.detached(priority: .userInitiated, operation: work)
        return try await withTaskCancellationHandler {
            try await operation.value
        } onCancel: {
            operation.cancel()
        }
    }

    private nonisolated static func createOutput(
        document: OpenedDocument, translatedUnits: [String], target: Language, incomplete: Bool = false
    ) throws -> URL {
        try Task.checkCancellation()
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("DeepL-oFM-Files", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)

        let base = document.url.deletingPathExtension().lastPathComponent
        let output = directory.appendingPathComponent("\(base)_\(target.code)\(incomplete ? "_incomplete" : "").\(document.kind.fileExtension)")
        do {
            try DocumentTranslator.write(document: document, translatedUnits: translatedUnits, to: output)
            try Task.checkCancellation()
            return output
        } catch {
            try? FileManager.default.removeItem(at: directory)
            throw error
        }
    }

    /// Writes the paragraphs that are ready, the rest stays in the source language.
    private func preparePartialOutput() async {
        guard let partial, self.completed > self.warningCount else { return }
        self.partial = nil
        let units = partial.texts
        guard let output = try? await Self.performFileWork({
            try Self.createOutput(document: partial.document, translatedUnits: units, target: partial.target, incomplete: true)
        }) else { return }
        guard !Task.isCancelled else {
            try? FileManager.default.removeItem(at: output.deletingLastPathComponent())
            return
        }
        isIncomplete = true
        isSaved = false
        outputURL = output
    }

    /// Stop on the user's request keeps what is already translated.
    func stop(language: AppLanguage) {
        guard isWorking, !isStopping else { return }
        guard partial != nil, completed > warningCount else {
            cancel()
            return
        }
        task?.cancel()
        isPreparingOutput = true
        isStopping = true
        task = Task { [weak self] in
            guard let self else { return }
            await preparePartialOutput()
            isStopping = false
            guard !Task.isCancelled else { return }
            isPreparingOutput = false
            state = outputURL == nil ? .idle : .failed(L10n.t("Translation stopped.", language))
        }
    }

    func cancel() {
        task?.cancel()
        task = nil
        state = .idle
        completed = 0
        total = 0
        warningCount = 0
        usingFallback = false
        fallbackLabel = nil
        isPreparingOutput = false
        removeTemporaryOutput()
    }

    func saveOutput(language: AppLanguage) {
        guard !isSaving, let outputURL else { return }
        let panel = NSSavePanel()
        panel.title = L10n.t("Save translation…", language)
        panel.nameFieldStringValue = outputURL.lastPathComponent
        if let kind, let type = kind.contentType { panel.allowedContentTypes = [type] }
        guard panel.runModal() == .OK, let destination = panel.url else { return }
        saveError = nil
        isSaving = true
        Task {
            defer { isSaving = false }
            do {
                try await Self.performFileWork {
                    try Self.saveCopy(from: outputURL, to: destination)
                }
                isSaved = true
            } catch {
                saveError = L10n.t("The file could not be saved.", language)
            }
        }
    }

    nonisolated static func saveCopy(from source: URL, to destination: URL) throws {
        let staging = destination.deletingLastPathComponent()
            .appendingPathComponent(".hymt-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: staging) }
        try FileManager.default.copyItem(at: source, to: staging)
        let result = staging.withUnsafeFileSystemRepresentation { from in
            destination.withUnsafeFileSystemRepresentation { to in
                rename(from, to)
            }
        }
        guard result == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }

    func reset() {
        guard !isSaving else { return }
        task?.cancel()
        task = nil
        removeTemporaryOutput()
        selectedURL = nil
        sourceCode = Language.auto.code
        detectedSource = nil
        formattedSize = nil
        kind = nil
        warningCount = 0
        isPreparingOutput = false
        outputURL = nil
        usingFallback = false
        fallbackLabel = nil
        state = .idle
        completed = 0
        total = 0
    }

    private func removeTemporaryOutput() {
        if let outputURL {
            try? FileManager.default.removeItem(at: outputURL.deletingLastPathComponent())
        }
        outputURL = nil
        saveError = nil
        isPreparingOutput = false
        isIncomplete = false
        isSaved = false
        isStopping = false
        partial = nil
    }
}
