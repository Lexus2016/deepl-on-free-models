import Foundation

/// Explicit, bounded checks with public fixture text; never reads a page or clipboard.
/// Явні обмежені перевірки штучним текстом; сторінки й буфер обміну не читаються.
enum TranslationAcceptanceProbe {
    static let sourceRuns = ["The river ", "bank", " is near the old bridge. Model: openai/gpt-4o."]

    struct Entry: Codable {
        let provider: String
        let passed: Bool
        let durationMilliseconds: Int
        let translatedRuns: [String]?
        let error: String?
    }

    struct Report: Codable {
        let sourceRuns: [String]
        let target: String
        let checks: [Entry]
        let passed: Bool
    }

    static func run(configuration: IOSTranslationConfiguration, service injectedService: TranslationService? = nil) async -> Report {
        let session = URLSessionConfiguration.ephemeral
        session.timeoutIntervalForResource = 30
        let service = injectedService ?? TranslationService(session: URLSession(configuration: session))
        var routes = [(configuration.provider.title, configuration.backend)]
        if let fallback = configuration.availableFallback {
            routes.append((configuration.fallbackProviderTitle ?? "Backup", fallback))
        }
        let keys = [configuration.apiKey, configuration.availableFallback?.apiKey ?? ""].filter { !$0.isEmpty }
        var checks: [Entry] = []
        for (name, backend) in routes {
            let start = ProcessInfo.processInfo.systemUptime
            do {
                try Task.checkCancellation()
                var remote = backend
                remote.preferLocalTranslation = false
                // Exactly one context request per configured route, with no retries.
                // Рівно один контекстний запит на налаштований маршрут, без повторів.
                let output = try await service.translateWebpageRuns(sourceRuns, target: Language.with(code: "uk")!, config: remote)
                let safe = output.map { value in
                    keys.reduce(value) { $0.replacingOccurrences(of: $1, with: "[redacted]") }
                }
                checks.append(Entry(provider: name, passed: true, durationMilliseconds: Int((ProcessInfo.processInfo.systemUptime - start) * 1000), translatedRuns: safe, error: nil))
            } catch {
                checks.append(Entry(provider: name, passed: false, durationMilliseconds: Int((ProcessInfo.processInfo.systemUptime - start) * 1000), translatedRuns: nil, error: SafariTranslationBridge.errorCode(for: error)))
                if Task.isCancelled { break }
            }
        }
        return Report(sourceRuns: sourceRuns, target: "uk", checks: checks, passed: !checks.isEmpty && checks.allSatisfy(\.passed))
    }
}
