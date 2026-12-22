import CryptoKit
import Foundation

/// Runs one browser message: a shared connection pool and an overall time budget.
/// Обробляє одне повідомлення браузера: спільні з'єднання й загальний ліміт часу.
enum SafariRequests {
    /// Reused so fragments share connections. Settings and keys are loaded per message, never kept here.
    /// Спільна служба зберігає з'єднання між фрагментами. Налаштування й ключі читаємо щоразу, тут їх немає.
    static let service = TranslationService(session: URLSession(configuration: sessionConfiguration))

    static var sessionConfiguration: URLSessionConfiguration {
        let configuration = URLSessionConfiguration.ephemeral
        // The bridge limits each attempt; this is the outer guard for a slow local model.
        // Кожну спробу обмежує міст; це зовнішня межа для повільної локальної моделі.
        configuration.timeoutIntervalForResource = 120
        // A shared session must not carry cookies from one account to another.
        // Спільна сесія не має переносити файли cookie між обліковими записами.
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        return configuration
    }

    /// Seconds for the whole message: the primary, or primary, backup and primary again.
    /// Секунди на все повідомлення: основний сервіс або основний, резервний і знову основний.
    static func budget(for configuration: IOSTranslationConfiguration) -> Int {
        let primary = configuration.backend.isLocalEndpoint ? 120 : 30
        guard let fallback = configuration.availableFallback else { return primary + 5 }
        let backup = fallback.isLocalEndpoint ? 120 : 30
        return min(primary * 2 + backup, max(primary, backup) == 120 ? 150 : 90) + 5
    }

    /// Changes whenever provider settings change; reveals neither addresses nor keys.
    /// Змінюється разом із налаштуваннями сервісу; не розкриває адрес чи ключів.
    static func source(for configuration: IOSTranslationConfiguration) -> String {
        let parts = [configuration.backend, configuration.availableFallback].map { backend in
            backend.map { [$0.baseURL, $0.model, "\($0.temperature)", "\($0.preferLocalTranslation == true)"] } ?? []
        }
        let digest = SHA256.hash(data: Data("\(parts)".utf8))
        return digest.prefix(8).map { String(format: "%02x", $0) }.joined()
    }

    static func reply(
        to message: [String: Any],
        loadConfiguration: () -> IOSTranslationConfiguration? = SystemTranslationSettings.load,
        service: TranslationService = service,
        limit: Duration? = nil
    ) async -> [String: Any] {
        guard let configuration = loadConfiguration() else { return ["error": "setup"] }
        let seconds = budget(for: configuration)
        let bridge = SafariTranslationBridge(loadConfiguration: { configuration }, service: service)
        if message["operation"] as? String == "status" {
            var status = await bridge.handle(message)
            status["source"] = source(for: configuration)
            // The page waits a little longer than the native side.
            // Сторінка чекає трохи довше, ніж застосунок.
            status["timeout"] = seconds + 5
            return status
        }
        return await withTaskGroup(of: [String: Any]?.self) { group in
            group.addTask { await bridge.handle(message) }
            group.addTask {
                do { try await Task.sleep(for: limit ?? .seconds(seconds)) } catch { return nil }
                return ["error": "timeout"]
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first ?? ["error": "cancelled"]
        }
    }
}
