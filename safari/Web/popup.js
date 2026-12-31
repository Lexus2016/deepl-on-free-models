const strings = globalThis.__deepLOFMStrings;
const supported = code => Object.hasOwn(strings, code) ? code : "en";
let language = supported(navigator.language.slice(0, 2).toLowerCase());
let source, timeout;
let tabId;
let providerLabel = "";
const elements = Object.fromEntries(["intro", "target", "target-label", "provider", "translate", "restore", "stop", "status", "notice", "missing", "download"].map(id => [id, document.getElementById(id)]));
const t = key => strings[language][key] || strings.en[key] || strings[language].translation;
function labels() {
  document.documentElement.lang = language;
  for (const key of ["intro", "translate", "restore", "stop", "notice"]) elements[key].textContent = t(key);
  elements["target-label"].textContent = t("target");
}
let missing = null, manualDownload = false;
function offerLanguage(state) {
  const failing = ["error", "waiting"].includes(state.phase) || state.failed > 0;
  missing = failing && state.missingLanguage ? state.missingLanguage : null;
  elements.missing.hidden = !missing;
  elements.download.hidden = missing?.platform !== "mac";
  if (!missing) return;
  const manual = missing.platform !== "mac" ? "badgeDownloadIOS" : manualDownload ? "badgeDownloadMac" : null;
  elements.missing.textContent = t("badgeMissingLanguage").replace("{pair}", missing.title) + (manual ? " " + t(manual) : "");
  elements.download.textContent = t("badgeDownload");
}
function render(state) {
  offerLanguage(state);
  elements.provider.textContent = state.local ? t("local") : state.usingFallback ? t("fallback") + ": " + (state.fallbackProvider || providerLabel) : providerLabel;
  const running = state.active ?? state.phase === "running";
  elements.translate.disabled = running;
  elements.translate.textContent = t(["error", "stopped"].includes(state.phase) && state.hasTranslation ? "resume" : "translate");
  elements.target.disabled = running;
  elements.stop.hidden = !running;
  elements.restore.hidden = !state.hasTranslation;
  let text = t(state.scanning ? "scanning" : state.phase === "error" ? state.error : state.phase);
  text = text.replace("{n}", state.completed).replace("{total}", state.total)
    .replace("{seconds}", Math.max(0, Math.ceil((state.retryAt - Date.now()) / 1000))).replace("{attempt}", state.retryAttempt);
  const reasons = ["error", "waiting"].includes(state.phase) && Array.isArray(state.providerErrors)
    ? state.providerErrors.filter(route=>typeof route?.provider==="string" && typeof route?.error==="string").slice(0,2)
      .map(route=>` ${route.provider}: ${t(Object.hasOwn(strings.en, "reason_"+route.error) ? "reason_"+route.error : "reason_other")}.`).join("") : "";
  elements.status.textContent = text + (state.failed ? t("failed").replace("{failed}", state.failed) : "") + (state.skipped ? t("skipped") : "") + reasons;
}
async function page(operation) {
  return browser.tabs.sendMessage(tabId, {type: "page-v2", operation, target: elements.target.value, language, source, timeout});
}
async function refresh() {
  try { render(await page("status")); } catch { /* Tab navigation ends the old job. / Перехід завершує попередній переклад. */ }
}
async function initialize() {
  labels();
  try {
    const configuration = await browser.runtime.sendMessage({type: "native", payload: {operation: "status"}});
    if (!configuration || configuration.error) throw new Error(configuration?.error || "native");
    language = supported(configuration.language);
    source = configuration.source; timeout = configuration.timeout;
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
    await browser.scripting.executeScript({target: {tabId}, files: ["strings.js", "content.js"]});
  } catch { elements.status.textContent = t("page"); return; }
  // Injected but silent: Safari may still hold files from before an update.
  // Скрипт вставлено, але він мовчить: Safari міг зберегти файли, старіші за оновлення.
  try { render(await page("start")); }
  catch { elements.status.textContent = t("restart"); }
});
elements.stop.addEventListener("click", async () => { try { render(await page("stop")); } catch {} });
elements.restore.addEventListener("click", async () => { try { render(await page("restore")); } catch {} });
elements.download.addEventListener("click", async () => {
  if (!missing) return;
  const {source, target} = missing;
  let response;
  try { response = await browser.runtime.sendMessage({type: "native", payload: {operation: "downloadLanguage", source, target}}); } catch {}
  manualDownload = response?.opened !== true;
  if (manualDownload) await refresh();
});
void initialize();
