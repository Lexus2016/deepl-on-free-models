import Foundation
import NaturalLanguage
import Translation

/// Installed models only; a missing pair leaves the configured providers in control.
/// Лише встановлені моделі; відсутня мовна пара передає роботу налаштованим сервісам.
struct AppleTranslationEngine {
    typealias Translate = (String, String?, String) async throws -> String?
    var translate: Translate = installedTranslation

    static var isSupported: Bool {
        if #available(macOS 26.0, iOS 26.0, *) { return true }
        return false
    }

    /// nil when the text is too short or mixed to be sure.
    static func language(of text: String) -> String? {
        let recognizer = NLLanguageRecognizer()
        recognizer.processString(String(text.prefix(4000)))
        guard let candidate = recognizer.languageHypotheses(withMaximum: 1).first,
              candidate.value >= 0.6, candidate.key != .undetermined else { return nil }
        return candidate.key.rawValue
    }

    static func installedTranslation(_ text: String, source: String?, target: String) async throws -> String? {
        try Task.checkCancellation()
        guard #available(macOS 26.0, iOS 26.0, *) else { return nil }
        let sourceCode: String
        if let source, source != "auto" {
            sourceCode = source
        } else {
            guard let detected = language(of: text) else { return nil }
            sourceCode = detected
        }
        guard sourceCode != target else { return text }
        let from = Locale.Language(identifier: sourceCode), to = Locale.Language(identifier: target)
        let availability: LanguageAvailability
        let session: TranslationSession
        if #available(macOS 26.4, iOS 26.4, *) {
            availability = LanguageAvailability(preferredStrategy: .lowLatency)
            guard await availability.status(from: from, to: to) == .installed else { return nil }
            session = TranslationSession(installedSource: from, target: to, preferredStrategy: .lowLatency)
        } else {
            availability = LanguageAvailability()
            guard await availability.status(from: from, to: to) == .installed else { return nil }
            session = TranslationSession(installedSource: from, target: to)
        }
        try Task.checkCancellation()
        let response = try await withTaskCancellationHandler {
            try await session.translate(text)
        } onCancel: {
            session.cancel()
        }
        try Task.checkCancellation()
        let result = response.targetText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !result.isEmpty else { return nil }
        return response.targetText
    }
}
