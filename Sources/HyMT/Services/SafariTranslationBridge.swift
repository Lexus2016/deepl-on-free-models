import Foundation
#if os(macOS)
import AppKit
#endif

/// Native-only boundary: browser messages never supply credentials or server URLs.
/// Захищена межа: повідомлення браузера не задають ключі чи адреси сервера.
struct SafariTranslationBridge: @unchecked Sendable {
    let loadConfiguration: () -> IOSTranslationConfiguration?
    var service = TranslationService()
    /// One answer may take this long; a local model may still have to load.
    /// Скільки чекаємо одну відповідь; локальна модель може ще завантажуватися.
    var attemptLimit: @Sendable (BackendConfig) -> Duration = { .seconds($0.isLocalEndpoint ? 120 : 30) }
    /// false where an extension cannot open the app.
    var openApp: @Sendable (URL) -> Bool = { url in
        #if os(macOS)
        return NSWorkspace.shared.open(url)
        #else
        return false
        #endif
    }

    func handle(_ message: [String: Any]) async -> [String: Any] {
        guard let configuration = loadConfiguration() else {
            return ["error": "setup"]
        }
        let language = configuration.interfaceLanguage
        let fallbackTitle = configuration.fallbackProviderTitle ?? "Backup"
        guard let operation = message["operation"] as? String else {
            return ["error": "request"]
        }
        if operation == "status" {
            let languages = Language.pickerOptions(in: language, includeAuto: false, query: "")
            return [
                "provider": configuration.provider.title,
                "localEnabled": configuration.preferLocalTranslation == true && AppleTranslationEngine.isSupported,
                "target": configuration.target.code,
                "language": language.resolved.rawValue,
                "ready": Self.ready(configuration.backend) || configuration.availableFallback != nil || (configuration.preferLocalTranslation == true && AppleTranslationEngine.isSupported),
                "fallbackProvider": configuration.availableFallback == nil ? "" : fallbackTitle,
                "languages": languages.map { ["code": $0.code, "name": $0.displayName(in: language)] }
            ]
        }
        if operation == "downloadLanguage" {
            guard let source = message["source"] as? String, let code = message["target"] as? String,
                  let target = Language.with(code: code),
                  let pair = AppleLanguagePair(source: source, target: target.code) else { return ["error": "request"] }
            return ["opened": openApp(pair.url)]
        }
        guard operation == "translate", message.keys.allSatisfy({ ["operation", "text", "target", "useFallback", "fallbackRequests", "runs"].contains($0) }),
              message["useFallback"] == nil || message["useFallback"] is Bool,
              message["fallbackRequests"] == nil || ((message["fallbackRequests"] as? Int).map { (0...20).contains($0) } ?? false),
              let text = message["text"] as? String,
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              text.utf16.count <= 2400,
              let targetCode = message["target"] as? String,
              let target = Language.with(code: targetCode) else {
            return ["error": "request"]
        }
        let runs: [String]
        if let value = message["runs"] {
            guard let supplied = value as? [String], (2...64).contains(supplied.count),
                  supplied.joined() == text else { return ["error": "request"] }
            runs = supplied
        } else { runs = [text] }
        if TokenRestorer.containsOnlyProtectedText(text) {
            return ["text": text, "runs": runs, "preserved": true,
                    "usingFallback": message["useFallback"] as? Bool ?? false,
                    "fallbackRequests": message["fallbackRequests"] as? Int ?? 0]
        }
        // Apple attempts do not increment or reset the provider recovery counter.
        // Спроби Apple не збільшують і не скидають лічильник відновлення сервісів.
        do {
            if let local = try await service.localWebpageRuns(runs, target: target, config: configuration.backend) {
                return ["text": local.joined(), "runs": local, "local": true, "provider": "Apple",
                        "usingFallback": message["useFallback"] as? Bool ?? false,
                        "fallbackRequests": message["fallbackRequests"] as? Int ?? 0]
            }
        } catch { return ["error": "cancelled"] }
        let fallback = configuration.availableFallback
        guard Self.ready(configuration.backend) || fallback != nil else {
            return await explaining(["error": "setup"], text: text, target: target, configuration: configuration)
        }
        var count = message["fallbackRequests"] as? Int ?? 0
        let probePrimary = count >= 20
        if probePrimary || message["useFallback"] as? Bool != true { count = 0 }
        let startWithFallback = fallback != nil && (!Self.ready(configuration.backend)
            || (message["useFallback"] as? Bool == true && !probePrimary))
        // Retry the primary once after a backup failure, never form an endless cycle.
        // Після відмови резервного ще раз пробуємо основний, без нескінченного циклу.
        let routes: [Bool] = fallback == nil ? [false] : (startWithFallback ? [true, false] : [false, true, false])
        var lastError: Error = TranslationError.emptyModel
        var lastUsedFallback = false
        var routeErrors: [Bool: String] = [:]
        var retryAfter: TimeInterval?
        // An unusable answer to one fragment says nothing about the provider:
        // ask the other one once, but do not move the whole page to it.
        // Непридатна відповідь на один фрагмент не означає, що сервіс не працює.
        var rejectedByModel = false
        func stay() -> Bool {
            // The page still leaves a primary that does not answer at all.
            // Сторінка все одно залишає основний сервіс, який зовсім не відповідає.
            routeErrors[false].map { $0 != "translation" } ?? startWithFallback
        }
        for useFallback in routes {
            if rejectedByModel, routeErrors[useFallback] != nil { continue }
            if Task.isCancelled { return ["error": "cancelled"] }
            let config = useFallback ? fallback! : configuration.backend
            guard Self.ready(config) else { continue }
            lastUsedFallback = useFallback
            if useFallback { count = min(20, count + 1) }
            do {
                var remoteConfig = config
                remoteConfig.preferLocalTranslation = false
                let request = remoteConfig
                let translatedRuns = try await Self.limited(to: attemptLimit(config)) {
                    if runs.count > 1 { return try await service.translateWebpageRuns(runs, target: target, config: request) }
                    return [try await translated(text, target: target, config: request).text]
                }
                let sticky = rejectedByModel ? stay() : useFallback
                return ["text": translatedRuns.joined(), "runs": translatedRuns, "local": false, "usingFallback": sticky,
                        "fallbackRequests": sticky ? count : 0,
                        "provider": useFallback ? fallbackTitle : configuration.provider.title]
            } catch {
                lastError = error
                if error is CancellationError || (error as? URLError)?.code == .cancelled || Task.isCancelled { return ["error": "cancelled"] }
                routeErrors[useFallback] = Self.errorCode(for: error)
                if routeErrors[useFallback] == "translation" { rejectedByModel = true }
                if let error = error as? TranslationError, case .rateLimited(let delay) = error,
                   let delay, delay.isFinite, delay >= 0 {
                    retryAfter = max(retryAfter ?? 0, delay)
                }
            }
        }
        // One fragment without a translation must not stop the page.
        // Один фрагмент без перекладу не має зупиняти сторінку.
        var result: [String: Any] = ["error": rejectedByModel ? "translation" : Self.errorCode(for: lastError)]
        // Categories and public provider names only; never include response bodies.
        // Лише категорії й відкриті назви сервісів; без тексту їхніх відповідей.
        result["providerErrors"] = [false, true].compactMap { isFallback -> [String: String]? in
            guard let error = routeErrors[isFallback] else { return nil }
            return ["provider": isFallback ? fallbackTitle : configuration.provider.title,
                    "error": error]
        }
        if let retryAfter { result["retryAfter"] = retryAfter }
        if fallback != nil || message["useFallback"] as? Bool == true {
            let sticky = rejectedByModel ? stay() : lastUsedFallback
            result["usingFallback"] = sticky
            result["fallbackRequests"] = sticky ? count : 0
            result["provider"] = lastUsedFallback ? fallbackTitle : configuration.provider.title
        }
        return await explaining(result, text: text, target: target, configuration: configuration)
    }

    /// A failure must say that a download would have kept this text on the device.
    /// Помилка має казати, що після завантаження мови текст перекладався б на пристрої.
    private func explaining(
        _ failure: [String: Any], text: String, target: Language, configuration: IOSTranslationConfiguration
    ) async -> [String: Any] {
        guard let pair = await service.missingAppleLanguage(
            text: text, target: target, config: configuration.backend
        ) else { return failure }
        #if os(macOS)
        let platform = "mac"
        #else
        let platform = "ios"
        #endif
        var result = failure
        result["missingLanguage"] = [
            "source": pair.source, "target": pair.target,
            "title": pair.title(in: configuration.interfaceLanguage), "platform": platform
        ]
        return result
    }

    private static func limited<T: Sendable>(
        to limit: Duration, _ work: @escaping @Sendable () async throws -> T
    ) async throws -> T {
        try await withThrowingTaskGroup(of: T.self) { group in
            defer { group.cancelAll() }
            group.addTask(operation: work)
            group.addTask {
                try await Task.sleep(for: limit)
                throw TranslationError.timedOut
            }
            return try await group.next()!
        }
    }

    private static func ready(_ config: BackendConfig) -> Bool {
        !config.model.isEmpty && (!config.requiresAPIKey || !config.apiKey.isEmpty)
    }

    private func translated(_ text: String, target: Language, config: BackendConfig) async throws -> (text: String, warning: Bool) {
        let result = try await service.translateWebpageFragment(text: text, target: target, config: config)
        guard !result.warning, !result.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw TranslationError.degenerateResponse
        }
        return result
    }

    /// Expose stable categories, never provider responses, URLs or credentials.
    /// Передаємо лише категорії, без відповідей сервісу, адрес чи ключів.
    static func errorCode(for error: Error) -> String {
        guard let error = error as? TranslationError else { return "connection" }
        switch error {
        case .emptyResponse, .degenerateResponse: return "translation"
        case .rateLimited: return "rateLimited"
        case .timedOut: return "timeout"
        case .missingAPIKey, .emptyModel, .invalidURL, .modelNotFound: return "setup"
        case .http(let code):
            if code == 429 { return "rateLimited" }
            if [400, 401, 403, 422].contains(code) { return "setup" }
            return "connection"
        case .connection, .unexpectedResponse: return "connection"
        case .backend: return "setup"
        }
    }
}
