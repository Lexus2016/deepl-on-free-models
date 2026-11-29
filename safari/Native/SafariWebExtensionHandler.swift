import Foundation
import SafariServices

final class SafariWebExtensionHandler: NSObject, NSExtensionRequestHandling {
    func beginRequest(with context: NSExtensionContext) {
        guard let item = context.inputItems.first as? NSExtensionItem,
              let message = item.userInfo?[SFExtensionMessageKey] as? [String: Any] else {
            reply(["error": "request"], to: context)
            return
        }
        Task {
            let session = URLSessionConfiguration.ephemeral
            session.timeoutIntervalForRequest = 25
            session.timeoutIntervalForResource = 30
            let bridge = SafariTranslationBridge(
                loadConfiguration: SystemTranslationSettings.load,
                service: TranslationService(session: URLSession(configuration: session))
            )
            reply(await bridge.handle(message), to: context)
        }
    }

    private func reply(_ result: [String: Any], to context: NSExtensionContext) {
        let item = NSExtensionItem()
        item.userInfo = [SFExtensionMessageKey: result]
        context.completeRequest(returningItems: [item])
    }
}
