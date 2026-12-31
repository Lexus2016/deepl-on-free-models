import AppKit
import SwiftUI
import Translation

/// Says which on-device language is missing and downloads it with the system dialog.
/// Показує, якої мови бракує на пристрої, і завантажує її через системне вікно.
struct AppleLanguageBanner: View {
    @EnvironmentObject private var app: AppState
    let request: AppState.AppleDownload

    var body: some View {
        if #available(macOS 26.0, *) {
            AppleLanguageDownload(request: request, language: app.settings.interfaceLanguage) {
                app.appleDownload = nil
            }
        }
    }
}

@available(macOS 26.0, *)
private struct AppleLanguageDownload: View {
    enum Phase { case offered, waiting, done, failed }

    let request: AppState.AppleDownload
    let language: AppLanguage
    let close: () -> Void
    @State private var phase = Phase.offered
    @State private var configuration: TranslationSession.Configuration?

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: phase == .done ? "checkmark.circle.fill" : "arrow.down.circle")
                .foregroundStyle(phase == .done ? Theme.success : Theme.accent)
            Text(message)
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            switch phase {
            case .offered:
                Button(L10n.t("Download", language)) { download() }
                    .buttonStyle(.borderedProminent)
            case .waiting:
                ProgressView().controlSize(.small)
            case .failed:
                Button(L10n.t("Open System Settings", language)) {
                    if let url = URL(string: "x-apple.systempreferences:com.apple.Localization-Settings.extension") {
                        NSWorkspace.shared.open(url)
                    }
                }
                Button(L10n.t("Retry", language)) { download() }
            case .done:
                EmptyView()
            }
            Button(action: close) { Image(systemName: "xmark") }
                .buttonStyle(.plain)
                .accessibilityLabel(L10n.t("Close", language))
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(Theme.accent.opacity(0.12))
        .modifier(AppleModelPreparation(configuration: configuration))
        .task {
            // A click on a webpage has already asked for the download.
            // Натискання на вебсторінці вже було проханням завантажити.
            if await installed() { phase = .done } else if request.startsAtOnce { download() }
        }
        // The system dialog may return before the model has arrived.
        // Системне вікно може закритися раніше, ніж модель завантажиться.
        .task(id: phase) {
            while phase == .waiting || phase == .failed {
                try? await Task.sleep(for: .seconds(2))
                guard !Task.isCancelled else { return }
                if await installed() { phase = .done }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .appleDownloadFailed)) { _ in
            if phase == .waiting { phase = .failed }
        }
    }

    private var message: String {
        let title = request.pair.title(in: language)
        switch phase {
        case .offered: return L10n.format("Offline translation is not downloaded: %@.", language, title)
        case .waiting: return L10n.format("Downloading %@. Confirm the system dialog if it appears.", language, title)
        case .done: return L10n.format("Downloaded: %@. Translate again to use it.", language, title)
        case .failed:
            return L10n.format("Could not download %@. Add it in Language & Region → Translation Languages.", language, title)
        }
    }

    private func installed() async -> Bool {
        await AppleTranslationEngine.status(from: request.pair.source, to: request.pair.target) == .installed
    }

    private func download() {
        phase = .waiting
        if configuration != nil {
            configuration?.invalidate()
            return
        }
        let source = Locale.Language(identifier: request.pair.source)
        let target = Locale.Language(identifier: request.pair.target)
        if #available(macOS 26.4, *) {
            configuration = TranslationSession.Configuration(source: source, target: target, preferredStrategy: .lowLatency)
        } else {
            configuration = TranslationSession.Configuration(source: source, target: target)
        }
    }
}

@available(macOS 26.0, *)
private struct AppleModelPreparation: ViewModifier {
    let configuration: TranslationSession.Configuration?

    func body(content: Content) -> some View {
        content.translationTask(configuration) { session in
            do {
                try await session.prepareTranslation()
            } catch {
                NotificationCenter.default.post(name: .appleDownloadFailed, object: nil)
            }
        }
    }
}

extension Notification.Name {
    static let appleDownloadFailed = Notification.Name("ua.admin.hymt.apple-download-failed")
}
