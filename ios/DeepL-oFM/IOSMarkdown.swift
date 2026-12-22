import Foundation

enum IOSMarkdown {
    private static let markers: [(pattern: String, replacement: String)] = [
        ("(?m)^[ \\t]{0,3}#{1,6}[ \\t]+", ""),
        ("(?m)^[ \\t]{0,3}>[ \\t]?", ""),
        ("\\*\\*([^*]+)\\*\\*", "$1"),
        ("__([^_]+)__", "$1"),
        ("(?<![\\w*])\\*([^*\\n]+)\\*(?![\\w*])", "$1"),
        ("(?<![\\w_])_([^_\\n]+)_(?![\\w_])", "$1"),
        ("(?m)^[ \\t]*```.*$\\n?", ""),
        ("`([^`\\n]+)`", "$1"),
        ("!\\[[^\\]]*\\]\\([^)]*\\)", ""),
        ("\\[([^\\]]+)\\]\\([^)]*\\)", "$1")
    ]
    private static let listMarkers: [(pattern: String, replacement: String)] = [
        ("(?m)^[ \\t]*[-*+][ \\t]+", ""),
        ("(?m)^[ \\t]*\\d+[.)][ \\t]+", "")
    ]

    /// Plain text without Markdown formatting. Lists keep their numbers and dashes.
    /// Текст без оформлення Markdown. Списки зберігають номери й риски.
    static func plain(_ text: String) -> String {
        strip(markers, from: text)
    }

    /// Removes only the kinds of markup the source never had, so list numbers,
    /// dialogue dashes, "2026. " or `__init__` survive Copy and Replace.
    /// Прибирає лише розмітку, якої не було в оригіналі: номери, риски й `__init__` лишаються.
    static func faithful(_ text: String, source: String) -> String {
        strip((markers + listMarkers).filter {
            source.range(of: $0.pattern, options: .regularExpression) == nil
        }, from: text)
    }

    /// Selected text may start or end with line breaks; a replacement keeps them.
    /// Виділений текст може починатися чи закінчуватися новим рядком; заміна це зберігає.
    static func withEdges(of source: String, _ text: String) -> String {
        guard source.contains(where: { !$0.isWhitespace }) else { return text }
        return source.prefix(while: \.isWhitespace) + text + String(source.reversed().prefix(while: \.isWhitespace).reversed())
    }

    private static func strip(_ rules: [(pattern: String, replacement: String)], from text: String) -> String {
        rules.reduce(text) {
            $0.replacingOccurrences(of: $1.pattern, with: $1.replacement, options: .regularExpression)
        }.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Inline formatting with the original line breaks kept.
    static func rendered(_ text: String) -> AttributedString {
        if let attributed = try? AttributedString(
            markdown: text,
            options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        ) {
            return attributed
        }
        return AttributedString(text)
    }
}
