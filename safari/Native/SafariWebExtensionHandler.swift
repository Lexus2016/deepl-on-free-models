import Foundation
import SafariServices

final class SafariWebExtensionHandler: NSObject, NSExtensionRequestHandling {
    func beginRequest(with context: NSExtensionContext) {
        guard let item = context.inputItems.first as? NSExtensionItem,
              let message = item.userInfo?[SFExtensionMessageKey] as? [String: Any] else {
            reply(["error": "request"], to: context)
            return
        }
        Task { reply(await SafariRequests.reply(to: message), to: context) }
    }

    private func reply(_ result: [String: Any], to context: NSExtensionContext) {
        let item = NSExtensionItem()
        item.userInfo = [SFExtensionMessageKey: result]
        context.completeRequest(returningItems: [item])
    }
}
