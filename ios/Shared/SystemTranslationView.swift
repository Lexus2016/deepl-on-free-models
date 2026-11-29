import SwiftUI
import TranslationUIProvider
import OSLog

@available(iOS 18.4, *)
struct SystemTranslationView: View {
    let context: any TranslationUIProviderContext
    let configuration: IOSTranslationConfiguration?
    var model: TranslationModel?

    init(context: any TranslationUIProviderContext, configuration: IOSTranslationConfiguration?, model: TranslationModel? = nil) {
        self.context = context
        self.configuration = configuration
        self.model = model
    }

    var body: some View {
        translationView
            .onAppear { context.expandSheet() }
            .onChange(of: context.inputText, initial: true) { _, text in
                // Counts only: never record a message, substring, hash or clipboard contents.
                // Лише кількість: не записуємо повідомлення, уривки, хеші чи буфер обміну.
                let logger = Logger(subsystem: "ua.admin.hymt.ios", category: "SystemTranslationInput")
                let count = text?.characters.count ?? 0
                let missing = text == nil
                logger.notice("System input / Системний текст: missing / відсутній=\(missing, privacy: .public), characters / символів=\(count, privacy: .public)")
            }
    }

    var translationView: InlineTranslationView {
        // Observe late input inside the view body, not the scene builder.
        // Відстежуємо відкладений текст у тілі екрана, а не під час створення сцени.
        InlineTranslationView(
            sourceText: context.inputText.map { String($0.characters) } ?? "",
            onTranslationStarted: { context.expandSheet() },
            onReplace: context.allowsReplacement
                ? { context.finish(translation: AttributedString($0)) }
                : nil,
            configuration: configuration,
            automaticallyTranslate: true,
            model: model
        )
    }
}
