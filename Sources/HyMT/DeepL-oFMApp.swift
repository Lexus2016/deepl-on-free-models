import AppKit
import Darwin
import Dispatch
import SwiftUI

@main
struct DeepLoFMApp: App {
    static func main() {
        #if DEBUG
        if let index = CommandLine.arguments.firstIndex(of: "--safari-test-server"),
           CommandLine.arguments.indices.contains(index + 1),
           let url = URL(string: CommandLine.arguments[index + 1]),
           url.scheme == "http", url.host == "127.0.0.1" {
            let fixture = IOSTranslationConfiguration(
                provider: .custom, baseURL: url.absoluteString, model: "test", apiKey: "",
                targetCode: "en", interfaceLanguage: .uk, style: .auto, tone: .standard
            )
            exit(SystemTranslationSettings.save(fixture) ? EXIT_SUCCESS : EXIT_FAILURE)
        }
        #endif
        if CommandLine.arguments.contains("--verify-translation-providers") {
            // This explicit operator command uses only fixed public fixture text.
            // Явна команда перевірки використовує лише фіксований штучний текст.
            guard let configuration = SystemTranslationSettings.load() else {
                print("{\"passed\":false,\"error\":\"setup\"}")
                exit(EXIT_FAILURE)
            }
            Task.detached {
                let report = await TranslationAcceptanceProbe.run(configuration: configuration)
                let encoder = JSONEncoder()
                encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
                if let data = try? encoder.encode(report) {
                    FileHandle.standardOutput.write(data)
                    FileHandle.standardOutput.write(Data("\n".utf8))
                }
                exit(report.passed ? EXIT_SUCCESS : EXIT_FAILURE)
            }
            dispatchMain()
        }
        if CommandLine.arguments.contains("--sync-safari-settings") {
            // Refresh shared settings without interrupting an already running app.
            // Оновлюємо спільні налаштування, не перериваючи відкритий застосунок.
            let configuration = AppSettings().safariConfiguration
            let saved = SystemTranslationSettings.save(configuration)
            if saved {
                // Public readiness only; never print keys, models or server addresses.
                // Лише відкритий стан готовності, без ключів, моделей чи адрес сервісів.
                print("Safari settings synced / Налаштування Safari оновлено; backup ready / резервний готовий: \(configuration.availableFallback != nil)")
            }
            exit(saved ? EXIT_SUCCESS : EXIT_FAILURE)
        }
        let descriptor: Int32
        do {
            guard let acquired = try AppInstance.acquire() else {
                AppInstance.reopen()
                return
            }
            descriptor = acquired
        } catch {
            let alert = NSAlert()
            let language = AppLanguage.systemResolved
            alert.messageText = L10n.t("Could not open DeepL-oFM.", language)
            alert.informativeText = L10n.t("Quit DeepL-oFM if it is running, then try again.", language)
            alert.runModal()
            return
        }
        defer { close(descriptor) }

        // Builds before 14 have no process lock. Route the launch to the
        // installed copy if one of those builds is still running.
        // Попередні збірки не використовують блокування процесу.
        if AppInstance.reopenLegacyInstance() { return }
        run()
    }

    private static func run() {
        runSwiftUIApp(Self.self)
    }

    private static func runSwiftUIApp<Application: App>(_ application: Application.Type) {
        Application.main()
    }

    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var app = AppState()

    var body: some Scene {
        // One window only: a group would open another for every link.
        Window("DeepL-oFM", id: "main") {
            RootView()
                .environmentObject(app)
        }
        .windowResizability(.contentMinSize)
        .defaultSize(width: 1220, height: 800)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button(L10n.t("Translate file…", app.settings.interfaceLanguage)) {
                    app.tab = .files
                    app.files.chooseFile(language: app.settings.interfaceLanguage)
                }
                .keyboardShortcut("o", modifiers: .command)
                .disabled(app.files.isWorking || app.files.isSaving)

                Button(L10n.t("Save translation…", app.settings.interfaceLanguage)) {
                    app.files.saveOutput(language: app.settings.interfaceLanguage)
                }
                .keyboardShortcut("s", modifiers: .command)
                .disabled(app.files.outputURL == nil || app.files.isSaving)
            }

            CommandGroup(after: .appInfo) {
                Button(L10n.t("Check for Updates…", app.settings.interfaceLanguage)) {
                    app.checkForUpdates()
                }
            }

            CommandMenu(L10n.t("Translation", app.settings.interfaceLanguage)) {
                Button(L10n.t(app.tab == .write ? "Improve text" : "Translate now", app.settings.interfaceLanguage)) {
                    app.runPrimaryAction()
                }
                .keyboardShortcut(.return, modifiers: .command)

                Button(L10n.t("Translate clipboard", app.settings.interfaceLanguage)) {
                    app.translateClipboard()
                }

                Button(L10n.t("Translate selection", app.settings.interfaceLanguage)) {
                    app.translateSelection()
                }

                Button(L10n.t("Swap languages", app.settings.interfaceLanguage)) {
                    app.swapLanguages()
                }
                .keyboardShortcut("s", modifiers: [.command, .shift])
                .disabled(app.tab != .translate)

                Divider()

                Button(L10n.t("Copy translation", app.settings.interfaceLanguage)) {
                    app.copyResult()
                }
                .keyboardShortcut("c", modifiers: [.command, .shift])
            }

            CommandGroup(replacing: .appSettings) {
                Button(L10n.t("Settings…", app.settings.interfaceLanguage)) {
                    app.showWindow()
                    app.tab = .settings
                }
                .keyboardShortcut(",", modifiers: .command)

                Button(L10n.t("Back to translation", app.settings.interfaceLanguage)) {
                    app.tab = .translate
                }
                .keyboardShortcut(.cancelAction)
                .disabled(app.tab != .settings)

                Button(L10n.t("Install extension in Safari", app.settings.interfaceLanguage)) {
                    app.showWindow()
                    app.showSafariExtensionSetup = true
                }
            }
        }
    }
}

enum AppInstance {
    static let bundleID = "ua.admin.hymt"
    static let reopenRequest = Notification.Name("ua.admin.hymt.reopen-process")

    static func acquire(at url: URL? = nil) throws -> Int32? {
        let lockURL: URL
        if let url {
            lockURL = url
        } else {
            let selector = Int32(_CS_DARWIN_USER_TEMP_DIR)
            let count = confstr(selector, nil, 0)
            guard count > 0 else { throw POSIXError(.ENOENT) }
            var path = [CChar](repeating: 0, count: count)
            guard confstr(selector, &path, path.count) == count else { throw POSIXError(.EIO) }
            lockURL = path.withUnsafeBufferPointer {
                URL(fileURLWithPath: String(cString: $0.baseAddress!), isDirectory: true)
                    .appendingPathComponent("ua.admin.hymt.instance.lock")
            }
        }
        let descriptor = open(lockURL.path, O_CREAT | O_CLOEXEC | O_NOFOLLOW | O_RDWR, 0o600)
        guard descriptor >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        if flock(descriptor, LOCK_EX | LOCK_NB) == 0 { return descriptor }
        let failure = errno
        close(descriptor)
        if failure == EWOULDBLOCK { return nil }
        throw POSIXError(POSIXErrorCode(rawValue: failure) ?? .EIO)
    }

    static func reopen() {
        DistributedNotificationCenter.default().postNotificationName(
            reopenRequest, object: nil, userInfo: nil, deliverImmediately: true
        )
    }

    @MainActor
    static func reopenLegacyInstance() -> Bool {
        guard let running = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).first(where: {
            guard $0.processIdentifier != getpid(), !$0.isTerminated,
                  let url = $0.bundleURL, let bundle = Bundle(url: url),
                  let version = bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String,
                  let build = Int(version) else { return false }
            return build < 14
        }), let url = running.bundleURL else { return false }
        let options = NSWorkspace.OpenConfiguration()
        options.activates = true
        NSWorkspace.shared.openApplication(at: url, configuration: options)
        return true
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    /// A link that may arrive before any window is ready to take it.
    @MainActor static var pendingLink: URL?

    /// Handled here so that SwiftUI does not open one more window for every link.
    /// Обробляємо тут, щоб SwiftUI не відкривав нове вікно на кожне посилання.
    func application(_ application: NSApplication, open urls: [URL]) {
        Self.pendingLink = urls.last
        NotificationCenter.default.post(name: .openLink, object: nil)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.appearance = NSAppearance(named: .darkAqua)
        let showInDock = UserDefaults.standard.object(forKey: "hymt.showInDock") as? Bool ?? true
        NSApp.setActivationPolicy(showInDock ? .regular : .accessory)
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(reopenFromDuplicate), name: AppInstance.reopenRequest, object: nil
        )
        DispatchQueue.main.async {
            NSApp.activate()
        }
    }

    @objc private func reopenFromDuplicate() {
        NotificationCenter.default.post(name: .showMainWindow, object: nil)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldSaveApplicationState(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldRestoreApplicationState(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            if let window = sender.windows.first(where: { $0.canBecomeMain }) {
                window.makeKeyAndOrderFront(nil)
            } else {
                NotificationCenter.default.post(name: .showMainWindow, object: nil)
            }
        }
        return true
    }
}
