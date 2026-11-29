import SwiftUI
#if os(macOS)
import SafariServices
#endif

/// Installation help never enables the extension or grants website access itself.
/// Інструкція не вмикає розширення й не надає доступ до сайтів самостійно.
struct SafariExtensionSetupButton: View {
    let language: AppLanguage
    #if os(macOS)
    @EnvironmentObject private var app: AppState
    #else
    @State private var showingInstructions = false
    #endif

    var body: some View {
        Button {
            #if os(macOS)
            app.showSafariExtensionSetup = true
            #else
            showingInstructions = true
            #endif
        } label: {
            Label(L10n.t("Install extension in Safari", language), systemImage: "safari")
        }
        .accessibilityIdentifier("safari-extension-setup")
        #if !os(macOS)
        .sheet(isPresented: $showingInstructions) {
            SafariExtensionSetupView(language: language)
        }
        #endif
    }
}

struct SafariExtensionSetupView: View {
    let language: AppLanguage
    @Environment(\.dismiss) private var dismiss
    @State private var openingSettings = false
    @State private var settingsError = false

    private var firstStep: String {
        #if os(macOS)
        return "Open Safari → Settings → Extensions."
        #else
        if #available(iOS 18, *) {
            return "Open Settings → Apps → Safari → Extensions."
        }
        return "Open Settings → Safari → Extensions."
        #endif
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    Text(L10n.t("Install extension in Safari", language))
                        .font(.title2.bold())
                        .accessibilityAddTraits(.isHeader)
                    Text(L10n.t("The extension is already included in DeepL-oFM. Enable it in Safari to translate webpages.", language))
                        .foregroundStyle(.secondary)
                    step(1, firstStep)
                    step(2, "Turn on DeepL-oFM and allow access to the websites you want to translate.")
                    step(3, "Open a webpage in Safari, choose DeepL-oFM in the extensions menu, select a language and press Translate page.")
                    Text(L10n.t("The extension updates with the app. Safari may ask you to approve new permissions after an update.", language))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 24)
                .padding(.top, 24)
                .padding(.bottom, 20)
            }
            if settingsError {
                Text(L10n.t("Could not open Safari settings. Open Safari → Settings → Extensions manually.", language))
                    .foregroundStyle(.red)
                    .accessibilityIdentifier("safari-settings-error")
                    .padding(.horizontal, 24)
                    .padding(.bottom, 12)
            }
            Divider()
            HStack {
                #if os(macOS)
                Button(L10n.t("Open Safari settings", language), action: openSafariSettings)
                    .disabled(openingSettings)
                    .accessibilityIdentifier("open-safari-settings")
                #endif
                Spacer()
                Button(L10n.t("Done", language)) { dismiss() }
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("safari-setup-done")
            }
            .padding(20)
        }
        .textSelection(.enabled)
        #if os(macOS)
        .frame(width: 540, height: 560)
        #endif
    }

    private func step(_ number: Int, _ key: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Text("\(number).")
                .fontWeight(.semibold)
            Text(L10n.t(key, language))
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("safari-setup-step-\(number)")
    }

    #if os(macOS)
    private func openSafariSettings() {
        openingSettings = true
        settingsError = false
        SFSafariApplication.showPreferencesForExtension(withIdentifier: "ua.admin.hymt.safari") { error in
            DispatchQueue.main.async {
                openingSettings = false
                settingsError = error != nil
            }
        }
    }
    #endif
}
