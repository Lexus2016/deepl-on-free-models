/* Relay only our extension's messages. No provider keys or URLs enter JavaScript.
   Передаємо лише власні повідомлення. Ключі та адреси сервісів недоступні JavaScript. */
browser.runtime.onMessage.addListener((message, sender) => {
  if (sender.id !== browser.runtime.id || message?.type !== "native") return;
  if (sender.tab && (sender.frameId !== 0 || !/^https?:\/\//.test(sender.url || ""))) return;
  const payload = message.payload;
  if (!payload || !["status", "translate", "downloadLanguage"].includes(payload.operation)) return;
  return browser.runtime.sendNativeMessage("ua.admin.hymt", payload)
    .catch(() => ({error: "native"}));
});
