const strings = {
  en: {
    intro: "Translate this page in place.", target: "Translate into", translate: "Translate page", resume: "Continue translation", restore: "Show original", stop: "Stop", scanning: "Checking text in this area…",
    notice: "After you tap Translate page, text on screen plus a 20% margin above and below is sent to this provider. New text is translated as you scroll. Input fields and passwords are skipped.",
    setup: "Open DeepL-oFM and configure your provider first.", native: "Open DeepL-oFM once, then reopen this extension.",
    page: "Open a regular website in Safari to translate it.", idle: "Ready when you are.", running: "Translating: {n} of {total}",
    done: "Translated: {n}. Scroll to translate more.", stopped: "Stopped. You can show the original or start again.", empty: "No readable text in this area. Scroll to continue.",
    fallback: "Backup provider", local: "Apple on device", waiting: "Request limit reached. Continuing in {seconds}s (attempt {attempt} of 3).",
    reason_rateLimited: "request limit", reason_translation: "translation could not be validated", reason_setup: "check settings", reason_connection: "connection unavailable",
    localNotice: "Installed Apple languages are tried on this device first. If unavailable, this provider receives the visible text plus a 20% margin and sentence context. New text translates as you scroll. Input fields and passwords are skipped.",
    storage: "Could not save the language. Choose it again.",
    failed: " Could not translate: {failed} fragments.", rateLimited: "The provider request limit was reached. Wait and start again.", connection: "The provider is unavailable. Check the connection and start again.",
    translation: "Translation stopped. Check your provider settings and try again.", large: "This page is too large. Try a shorter article or reader view.", request: "Could not translate this text.", skipped: " Changed page fragments were left as they are."
  },
  uk: {
    intro: "Перекладайте прямо на сторінці.", target: "Мова перекладу", translate: "Перекласти сторінку", resume: "Продовжити переклад", restore: "Показати оригінал", stop: "Зупинити", scanning: "Перевіряю текст у цій області…",
    notice: "Після натискання «Перекласти сторінку» текст на екрані із запасом 20% зверху й знизу буде надіслано цьому сервісу. Під час прокручування перекладатиметься новий текст. Поля введення та паролі пропускаються.",
    setup: "Спочатку відкрийте DeepL-oFM і налаштуйте сервіс перекладу.", native: "Відкрийте DeepL-oFM один раз, потім знову відкрийте розширення.",
    page: "Для перекладу відкрийте звичайну вебсторінку в Safari.", idle: "Можна починати.", running: "Перекладаю: {n} із {total}",
    done: "Перекладено: {n}. Прокручуйте для продовження.", stopped: "Зупинено. Можна повернути оригінал або почати знову.", empty: "У цій області немає тексту для перекладу. Прокручуйте далі.",
    fallback: "Резервний сервіс", local: "Apple на пристрої", waiting: "Ліміт запитів. Продовжу через {seconds} с (спроба {attempt} із 3).",
    reason_rateLimited: "ліміт запитів", reason_translation: "не вдалося перевірити переклад", reason_setup: "перевірте налаштування", reason_connection: "немає з’єднання",
    localNotice: "Спочатку пробуємо встановлені мови Apple на пристрої. Якщо вони недоступні, цей сервіс отримує видимий текст із запасом 20% і контекстом речення. Новий текст перекладається під час прокручування. Поля введення та паролі пропускаються.",
    storage: "Не вдалося зберегти мову. Виберіть її ще раз.",
    failed: " Не вдалося перекласти фрагментів: {failed}.", rateLimited: "Сервіс обмежив кількість запитів. Зачекайте й запустіть переклад знову.", connection: "Сервіс недоступний. Перевірте з’єднання й запустіть переклад знову.",
    translation: "Переклад зупинено. Перевірте налаштування сервісу та спробуйте ще раз.", large: "Ця сторінка завелика. Спробуйте коротшу статтю або режим читання.", request: "Не вдалося перекласти цей текст.", skipped: " Фрагменти, які змінилися на сайті, залишено без змін."
  }
};
let language = navigator.language.startsWith("uk") ? "uk" : "en";
let tabId;
let providerLabel = "";
const elements = Object.fromEntries(["intro", "target", "target-label", "provider", "translate", "restore", "stop", "status", "notice"].map(id => [id, document.getElementById(id)]));
const t = key => strings[language][key] || strings.en[key] || strings[language].translation;
function labels() {
  document.documentElement.lang = language;
  for (const key of ["intro", "translate", "restore", "stop", "notice"]) elements[key].textContent = t(key);
  elements["target-label"].textContent = t("target");
}
function render(state) {
  elements.provider.textContent = state.local ? t("local") : state.usingFallback ? t("fallback") + ": " + (state.fallbackProvider || providerLabel) : providerLabel;
  const running = state.active ?? state.phase === "running";
  elements.translate.disabled = running;
  elements.translate.textContent = t(state.phase === "error" && state.hasTranslation ? "resume" : "translate");
  elements.target.disabled = running;
  elements.stop.hidden = !running;
  elements.restore.hidden = !state.hasTranslation;
  let text = t(state.scanning ? "scanning" : state.phase === "error" ? state.error : state.phase);
  text = text.replace("{n}", state.completed).replace("{total}", state.total)
    .replace("{seconds}", Math.max(0, Math.ceil((state.retryAt - Date.now()) / 1000))).replace("{attempt}", state.retryAttempt);
  const reasons = ["error", "waiting"].includes(state.phase) && Array.isArray(state.providerErrors)
    ? state.providerErrors.filter(route=>typeof route?.provider==="string" && typeof route?.error==="string").slice(0,2)
      .map(route=>` ${route.provider}: ${t("reason_"+route.error)}.`).join("") : "";
  elements.status.textContent = text + (state.failed ? t("failed").replace("{failed}", state.failed) : "") + (state.skipped ? t("skipped") : "") + reasons;
}
async function page(operation) {
  return browser.tabs.sendMessage(tabId, {type: "page-v2", operation, target: elements.target.value, language});
}
async function refresh() {
  try { render(await page("status")); } catch { /* Tab navigation ends the old job. / Перехід завершує попередній переклад. */ }
}
async function initialize() {
  labels();
  try {
    const configuration = await browser.runtime.sendMessage({type: "native", payload: {operation: "status"}});
    if (!configuration || configuration.error) throw new Error(configuration?.error || "native");
    language = configuration.language === "uk" ? "uk" : "en";
    labels();
    if (configuration.localEnabled) elements.notice.textContent = t("localNotice");
    providerLabel = (configuration.localEnabled ? t("local") + " · " : "") + configuration.provider + (configuration.fallbackProvider ? " · " + t("fallback") + ": " + configuration.fallbackProvider : "");
    elements.provider.textContent = providerLabel;
    for (const language of configuration.languages) {
      const option = new Option(language.name, language.code);
      elements.target.add(option);
    }
    const saved = await browser.storage.local.get("targetLanguage");
    elements.target.value = configuration.languages.some(item => item.code === saved.targetLanguage)
      ? saved.targetLanguage : configuration.target;
    if (!configuration.ready) throw new Error("setup");
    const [tab] = await browser.tabs.query({active: true, currentWindow: true});
    if (!tab?.id || !/^https?:\/\//.test(tab.url || "")) throw new Error("page");
    tabId = tab.id;
    elements.translate.disabled = false;
    elements.target.disabled = false;
    elements.status.textContent = t("idle");
    await refresh();
    setInterval(refresh, 700);
  } catch (error) { elements.status.textContent = t(error.message); }
}
elements.target.addEventListener("change", async () => {
  try { await browser.storage.local.set({targetLanguage: elements.target.value}); }
  catch { elements.status.textContent = t("storage"); }
});
elements.translate.addEventListener("click", async () => {
  try {
    // Restore a legacy job before upgrading; old listeners ignore page-v2 messages.
    // Повертаємо оригінал старого перекладу; старі обробники не реагують на page-v2.
    try { await browser.tabs.sendMessage(tabId, {type: "page", operation: "restore"}); } catch {}
    await browser.scripting.executeScript({target: {tabId}, files: ["content.js"]});
    render(await page("start"));
  } catch { elements.status.textContent = t("page"); }
});
elements.stop.addEventListener("click", async () => { try { render(await page("stop")); } catch {} });
elements.restore.addEventListener("click", async () => { try { render(await page("restore")); } catch {} });
void initialize();
