import ExtensionKit
import SwiftUI
import TranslationUIProvider

@main
struct DeepLoFMTranslationProvider: TranslationUIProviderExtension {
    var body: some TranslationUIProviderExtensionScene {
        TranslationUIProviderSelectedTextScene { context in
            SystemTranslationView(context: context, configuration: SystemTranslationSettings.load())
        }
    }
}
