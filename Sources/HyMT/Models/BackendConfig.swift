import Foundation

enum BackendKind: String, Codable, CaseIterable, Identifiable {
    case ollama
    case openAI

    var id: String { rawValue }

    var defaultBaseURL: String {
        switch self {
        case .ollama: return "http://127.0.0.1:11434"
        case .openAI: return "http://127.0.0.1:1234/v1"
        }
    }
}

struct BackendConfig: Sendable, Equatable, Codable {
    var kind: BackendKind
    var baseURL: String
    var model: String
    var apiKey: String
    var temperature: Double
    var topP: Double
    var topK: Int
    var repetitionPenalty: Double
    var contextWindow: Int
    var requiresAPIKey = false
    var preferLocalTranslation: Bool? = nil

    /// A model on this computer or in the local network works on one request at a time.
    var isLocalEndpoint: Bool {
        guard let host = URL(string: baseURL)?.host?.lowercased() else { return kind == .ollama }
        if host == "localhost" || host == "::1" || host.hasSuffix(".local") || !host.contains(where: { ".:".contains($0) }) {
            return true
        }
        let parts = host.split(separator: ".").compactMap { UInt8($0) }
        guard parts.count == 4 else { return false }
        return parts[0] == 127 || parts[0] == 10 || (parts[0] == 192 && parts[1] == 168)
            || (parts[0] == 169 && parts[1] == 254) || (parts[0] == 172 && (16...31).contains(parts[1]))
    }

    func usesSameEndpoint(as other: Self) -> Bool {
        kind == other.kind && baseURL == other.baseURL && model == other.model && apiKey == other.apiKey
    }
}
