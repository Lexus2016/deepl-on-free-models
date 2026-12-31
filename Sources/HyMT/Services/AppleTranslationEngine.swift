import Foundation
import NaturalLanguage
import Translation

/// A language pair Apple can translate once its model is downloaded.
/// Мовна пара, яку Apple перекладає після завантаження моделі.
struct AppleLanguagePair: Equatable, Sendable {
    static let scheme = "deeplofm"
    private static let host = "apple-language"

    let source: String
    let target: String

    init?(source: String, target: String) {
        // The codes may come from a link, so only plain language identifiers pass.
        // Коди можуть прийти з посилання, тому пропускаємо лише прості позначення мов.
        let shape = "^[a-z]{2,3}(-[A-Za-z]{2,4})?$"
        guard source.range(of: shape, options: .regularExpression) != nil,
              target.range(of: shape, options: .regularExpression) != nil,
              source != target else { return nil }
        self.source = source
        self.target = target
    }

    init?(url: URL) {
        guard url.scheme == Self.scheme, url.host() == Self.host,
              let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems,
              let source = items.first(where: { $0.name == "source" })?.value,
              let target = items.first(where: { $0.name == "target" })?.value else { return nil }
        self.init(source: source, target: target)
    }

    /// Opens the app on the download of this pair.
    var url: URL { URL(string: "\(Self.scheme)://\(Self.host)?source=\(source)&target=\(target)")! }

    func title(in language: AppLanguage) -> String {
        let locale = Locale(identifier: language.resolved.localeIdentifier)
        let name = { (code: String) in locale.localizedString(forIdentifier: code) ?? code }
        return "\(name(source)) → \(name(target))"
    }
}

/// Installed models only; a missing pair leaves the configured providers in control.
/// Лише встановлені моделі; відсутня мовна пара передає роботу налаштованим сервісам.
struct AppleTranslationEngine {
    typealias Translate = (String, String?, String) async throws -> String?
    typealias Missing = (String, String) async -> AppleLanguagePair?
    var translate: Translate = installedTranslation
    var missingPair: Missing = downloadablePair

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

    /// The pair of this text when Apple supports it but has no model yet.
    /// nil for an installed or unsupported pair, or when the language is unclear.
    static func downloadablePair(_ text: String, target: String) async -> AppleLanguagePair? {
        guard #available(macOS 26.0, iOS 26.0, *), let source = language(of: text),
              source.prefix(2) != target.prefix(2) else { return nil }
        // A few Latin or Cyrillic words are easily taken for another language.
        // Кілька слів латиницею чи кирилицею легко сплутати з іншою мовою.
        let ideographic = ["zh", "ja", "ko"].contains(String(source.prefix(2)))
        guard ideographic || text.lazy.filter(\.isLetter).prefix(20).count == 20 else { return nil }
        guard await status(from: source, to: target) == .supported else { return nil }
        return AppleLanguagePair(source: source, target: target)
    }

    /// The same strategy the translation itself asks for.
    @available(macOS 26.0, iOS 26.0, *)
    static func status(from source: String, to target: String) async -> LanguageAvailability.Status {
        let availability: LanguageAvailability
        if #available(macOS 26.4, iOS 26.4, *) {
            availability = LanguageAvailability(preferredStrategy: .lowLatency)
        } else {
            availability = LanguageAvailability()
        }
        return await availability.status(from: Locale.Language(identifier: source),
                                         to: Locale.Language(identifier: target))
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
        guard await status(from: sourceCode, to: target) == .installed else { return nil }
        let session: TranslationSession
        if #available(macOS 26.4, iOS 26.4, *) {
            session = TranslationSession(installedSource: from, target: to, preferredStrategy: .lowLatency)
        } else {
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
