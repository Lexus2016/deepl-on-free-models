/* Reversible, viewport-driven translation in Safari's isolated extension world.
   Зворотний переклад області екрана в ізольованому середовищі Safari. */
(() => {
  const version = "1.0.14";
  if (globalThis.__deepLOFMPage?.version === version) return;
  globalThis.__deepLOFMPage?.dispose?.();
  const excluded = "script,style,noscript,textarea,input:not([type=button],[type=submit],[type=reset]),select,option,pre,code,kbd,samp,svg,math,iframe,canvas,video,audio,object,embed,[contenteditable]:not([contenteditable='false']),[translate='no'],[aria-hidden='true'],.notranslate,template";
  let generation = 0, timer = null, observer = null, positionTimer = null, retryTimer = null, countdownTimer = null, target, pageURL, indicator = null, indicatorText = null, indicatorMeter = null;
  // A popup kept by Safari from before an update injects this file alone, without strings.js.
  // Панель, яку Safari зберіг до оновлення, вставляє лише цей файл, без strings.js.
  const builtIn = {
    scanning: "Checking text in this area…",
    fallback: "Backup provider",
    reason_rateLimited: "request limit",
    reason_translation: "translation could not be validated",
    reason_setup: "check settings",
    reason_connection: "connection unavailable",
    reason_timeout: "too slow or still loading the model",
    reason_other: "provider error",
    badgeRetry: "Retry",
    badgeClose: "Hide translation progress",
    badgeWaiting: "Request limit reached. Continuing in {seconds}s. Attempt {attempt} of 3.",
    badgeRateLimited: "Provider limit reached. Wait and start again.",
    badgeSetup: "Check provider settings in DeepL-oFM.",
    badgeConnection: "Cannot connect to the translation provider.",
    badgeTimeout: "The model is slow or still loading. Wait a little and press Retry.",
    badgeError: "Translation stopped after an error. Press Retry.",
    badgeStopped: "Translation stopped",
    badgeEmpty: "No text to translate in this area",
    badgeRunning: "Translating this area: {n} of {total}",
    badgeArea: "This area: {n} of {total}",
    badgeScroll: ". Scroll to continue.",
    badgeLocal: " Apple translation on device.",
    badgeFailed: " Failed: {failed}.",
    badgeMissingLanguage: "Offline translation is not downloaded: {pair}.", badgeDownload: "Download",
    badgeDownloadMac: "Open System Settings → General → Language & Region → Translation Languages.",
    badgeDownloadIOS: "Open Settings → Apps → Translate and download the language."
  };
  const strings = globalThis.__deepLOFMStrings ?? {en: builtIn}, systemLanguage = navigator.language.slice(0, 2).toLowerCase();
  let interfaceLanguage = Object.hasOwn(strings, systemLanguage) ? systemLanguage : "en", positionKey = "", dirty = false;
  let indicatorDismissed = false, indicatorRetry = null, indicatorClose = null, indicatorDownload = null;
  const scrollers = new Set();
  const scanCheckpoint = Symbol("scan-checkpoint");
  let records = new Map();
  // Reuse translations of repeated or returning text; bounded, in memory only, for one page session.
  // Повторно використовуємо переклад однакового тексту; обмежено, лише в пам'яті сторінки.
  const translations = new Map(), translationLimit = 1000;
  let translationSource = null, requestLimit = 155000;
  // Text a site keeps rewriting in one place (a countdown) must not send requests forever.
  // Текст, який сайт постійно змінює в тому самому місці, не має надсилати запити без кінця.
  const slots = new WeakMap(), quietPeriod = 30000;
  let wakeAt = Infinity, wakeTimer = null, waitSeconds = 0;
  const observed = {subtree: true, childList: true, characterData: true, attributes: true,
    attributeFilter: ["hidden", "style", "class", "open", "slot", "aria-hidden", "translate", "contenteditable"]};
  let observedRoots = new WeakSet();
  function observeRoot(root) {
    if (!observer || observedRoots.has(root)) return;
    observer.observe(root, observed);
    observedRoots.add(root);
  }
  const initialState = () => ({phase: "idle", active: false, scanning: false, local: false, usingFallback: false, fallbackRequests: 0, fallbackProvider: "", completed: 0, total: 0, skipped: 0, failed: 0, error: null, providerErrors: [], missingLanguage: null, manualDownload: false, retryAttempt: 0, retryAt: 0, block: {completed: 0, total: 0, failed: 0}});
  let state = initialState();
  const status = () => ({...state, version, hasTranslation: [...records.values()].some(record => record.parts.some(part => part.translated !== null))});
  globalThis.__deepLOFMPage = {status, version, dispose() {
    restore();
    browser.runtime.onMessage.removeListener?.(onMessage);
    removeEventListener("popstate", navigationChanged);
    removeEventListener("hashchange", navigationChanged);
    removeEventListener("pagehide", navigationChanged);
    globalThis.navigation?.removeEventListener("navigate", navigationChanged);
  }};

  const say = (key, values = {}) => Object.entries(values).reduce((text, [name, value]) => text.replace(`{${name}}`, value),
    strings[interfaceLanguage][key] || strings.en[key]);
  // Shown only beside a failure: a download would have kept that text on the device.
  // Лише поруч із помилкою: після завантаження мови цей текст переклався б на пристрої.
  const offersLanguage = () => Boolean(state.missingLanguage) && (["error", "waiting"].includes(state.phase) || state.block.failed > 0);
  async function downloadLanguage() {
    const {source, target} = state.missingLanguage;
    let response;
    try { response = await request({operation: "downloadLanguage", source, target}); } catch {}
    if (response?.opened !== true) { state.manualDownload = true; paint(); }
  }
  function describe(seconds) {
    const {completed, total, failed} = state.block;
    let text;
    if (state.phase === "waiting") text = say("badgeWaiting", {seconds, attempt: state.retryAttempt});
    else if (state.phase === "error") {
      const errors = {rateLimited: "badgeRateLimited", setup: "badgeSetup", connection: "badgeConnection", timeout: "badgeTimeout"};
      text = say(errors[state.error] || "badgeError");
    } else if (!state.active) text = say("badgeStopped");
    else if (dirty || state.scanning) text = say("scanning");
    else if (!total) text = say("badgeEmpty");
    else text = say(state.phase === "running" ? "badgeRunning" : "badgeArea", {n: completed, total})
      + (state.phase !== "running" ? say("badgeScroll") : "");
    if (state.local) text += say("badgeLocal");
    else if (state.usingFallback) text += " " + say("fallback") + (state.fallbackProvider ? ": " + state.fallbackProvider : "") + ".";
    if (failed) text += say("badgeFailed", {failed});
    if (["error", "waiting"].includes(state.phase)) {
      for (const route of state.providerErrors) {
        const known = ["rateLimited", "translation", "setup", "connection", "timeout"].includes(route.error);
        text += ` ${route.provider}: ${say("reason_" + (known ? route.error : "other"))}.`;
      }
    }
    if (offersLanguage()) {
      const {title, platform} = state.missingLanguage;
      const manual = platform !== "mac" ? "badgeDownloadIOS" : state.manualDownload ? "badgeDownloadMac" : null;
      text = say("badgeMissingLanguage", {pair: title}) + (manual ? " " + say(manual) : "") + " " + text;
    }
    return text;
  }

  function paint() {
    if (state.phase === "idle") { indicator?.remove(); indicator = null; return; }
    if (!indicator) {
      indicator = document.createElement("div");
      indicator.setAttribute("data-deepl-ofm-progress", "");
      indicator.setAttribute("translate", "no");
      indicator.setAttribute("role", "status");
      indicator.setAttribute("aria-live", "polite");
      indicator.style.cssText = "all:initial!important;position:fixed!important;right:12px!important;bottom:calc(12px + env(safe-area-inset-bottom, 0px))!important;z-index:2147483647!important;width:300px!important;max-width:calc(100vw - 24px)!important;pointer-events:none!important";
      const shadow = indicator.attachShadow({mode: "closed"});
      const style = document.createElement("style");
      style.textContent = ":host{color-scheme:light dark}.card{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:10px;font:13px/1.4 -apple-system,BlinkMacSystemFont,sans-serif;padding:12px 14px;border-radius:12px;background:#18313f;color:#fff;box-shadow:0 3px 18px #0003;overflow-wrap:anywhere}.actions{display:flex;flex-direction:column;align-items:flex-end;gap:6px}button{pointer-events:auto;min-width:32px;min-height:32px;border:1px solid #ffffff55;border-radius:6px;background:#ffffff12;color:#fff;font:12px -apple-system,BlinkMacSystemFont,sans-serif;cursor:pointer}button:focus-visible{outline:2px solid #56c4ef;outline-offset:2px}.close{font-size:20px}button[hidden],progress[hidden]{display:none!important}@media(pointer:coarse){button{min-width:44px;min-height:44px}}progress{display:block;width:100%;height:5px;margin-top:8px;accent-color:#56c4ef}";
      const card = document.createElement("div");
      card.className = "card";
      indicatorText = document.createElement("span"); indicatorText.setAttribute("aria-hidden", "true"); indicatorMeter = document.createElement("progress");
      const content = document.createElement("div"), actions = document.createElement("div");
      actions.className = "actions";
      indicatorRetry = document.createElement("button"); indicatorClose = document.createElement("button");
      indicatorRetry.type = indicatorClose.type = "button";
      indicatorClose.className = "close"; indicatorClose.textContent = "×";
      indicatorRetry.addEventListener("click", event => {
        event.stopPropagation();
        if (!["running", "waiting"].includes(state.phase)) start(target, interfaceLanguage);
      });
      indicatorClose.addEventListener("click", event => {
        event.stopPropagation(); indicatorDismissed = true; paint();
      });
      indicatorDownload = document.createElement("button"); indicatorDownload.type = "button";
      indicatorDownload.addEventListener("click", event => {
        event.stopPropagation();
        if (state.missingLanguage) void downloadLanguage();
      });
      actions.append(indicatorRetry, indicatorDownload, indicatorClose); content.append(indicatorText, indicatorMeter);
      card.append(content, actions); shadow.append(style, card);
      document.documentElement.append(indicator);
    }
    const {completed, total, failed} = state.block;
    // Hide completed areas without stopping observation or losing unfinished work.
    // Ховаємо завершені області, не зупиняючи спостереження й не втрачаючи незавершений текст.
    const settled = state.active && !dirty && !state.scanning && ["done", "empty"].includes(state.phase) && !failed && completed >= total;
    const display = indicatorDismissed || settled ? "none" : "block";
    if (indicator.style.getPropertyValue("display") !== display) indicator.style.setProperty("display", display, "important");
    const retryHidden = ["running", "waiting"].includes(state.phase) || !(state.phase === "error" || failed > 0);
    if (indicatorRetry.hidden !== retryHidden) indicatorRetry.hidden = retryHidden;
    const downloadHidden = !offersLanguage() || state.missingLanguage.platform !== "mac";
    if (indicatorDownload.hidden !== downloadHidden) indicatorDownload.hidden = downloadHidden;
    if (indicatorDownload.textContent !== say("badgeDownload")) indicatorDownload.textContent = say("badgeDownload");
    const retryLabel = say("badgeRetry"), closeLabel = say("badgeClose");
    if (indicatorRetry.textContent !== retryLabel) indicatorRetry.textContent = retryLabel;
    if (indicatorClose.getAttribute("aria-label") !== closeLabel) {
      indicatorClose.setAttribute("aria-label", closeLabel); indicatorClose.title = closeLabel;
    }
    const text = describe(Math.max(0, Math.ceil((state.retryAt - Date.now()) / 1000)));
    // Announce a wait once; a label ticking every second would be read aloud every second.
    // Оголошуємо паузу один раз; щосекундна зміна напису зачитувалася б щосекунди.
    const label = state.phase === "waiting" ? describe(waitSeconds) : text;
    if (indicatorText.textContent !== text) indicatorText.textContent = text;
    if (indicator.getAttribute("aria-label") !== label) indicator.setAttribute("aria-label", label);
    indicatorMeter.max = Math.max(1, total); indicatorMeter.value = completed;
    indicatorMeter.hidden = !total || !state.active;
  }
  function positions() {
    const view = globalThis.visualViewport;
    for (const element of scrollers) if (!element.isConnected) scrollers.delete(element);
    return [scrollX, scrollY, view?.offsetTop, view?.offsetLeft, view?.width, view?.height,
      ...[...scrollers].flatMap(element => [element.scrollTop, element.scrollLeft])].join(":");
  }

  function viewport() {
    const view = globalThis.visualViewport;
    const top = view?.offsetTop || 0, left = view?.offsetLeft || 0;
    const height = view?.height || innerHeight, width = view?.width || innerWidth;
    return {top: top - height * .2, bottom: top + height * 1.2, left, right: left + width,
      visibleTop: top, visibleBottom: top + height};
  }
  const intersects = (rect, box) => rect.width > 0 && rect.height > 0 && rect.right > box.left &&
    rect.left < box.right && rect.bottom > box.top && rect.top < box.bottom;
  function rects(node, start = 0, end = node.length) {
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, end);
    return [...range.getClientRects()].filter(rect => rect.width > 0 && rect.height > 0);
  }
  function readable(node, box) {
    const parent = node.nodeType === Node.ELEMENT_NODE ? node : (node.assignedSlot || node.parentElement || node.getRootNode()?.host);
    if (!parent || parent.closest(excluded)) return false;
    for (let element = parent; element; element = parentOf(element)) {
      if (element.matches(excluded)) return false;
      const style = getComputedStyle(element);
      if (["hidden", "collapse"].includes(style.visibility) || style.display === "none" || Number(style.opacity) === 0 ||
          style.contentVisibility === "hidden" || Number.parseFloat(style.fontSize) === 0 ||
          (style.webkitTextSecurity && style.webkitTextSecurity !== "none")) return false;
      const bounds = element.getBoundingClientRect();
      if (["auto", "scroll"].includes(style.overflowX) || ["auto", "scroll"].includes(style.overflowY)) scrollers.add(element);
      if (["hidden", "clip", "auto", "scroll"].includes(style.overflowX)) {
        box.left = Math.max(box.left, bounds.left); box.right = Math.min(box.right, bounds.right);
      }
      if (["hidden", "clip", "auto", "scroll"].includes(style.overflowY)) {
        box.top = Math.max(box.top, bounds.top); box.bottom = Math.min(box.bottom, bounds.bottom);
      }
      // Common screen-reader-only clips must stay private; nonempty clips remain readable.
      // Типове приховування для читачів екрана не надсилається; видимі обрізані блоки дозволено.
      if (/^rect\(0(?:px)?[, ]+0(?:px)?[, ]+0(?:px)?[, ]+0(?:px)?\)$/.test(style.clip) ||
          /^inset\(50%(?: 50%){0,3}\)$/.test(style.clipPath)) return false;
      const inset = style.clipPath.match(/^inset\(([^)]+)\)$/);
      if (inset) {
        const values = inset[1].split(/\s+round\s+/)[0].trim().split(/\s+/);
        const edges = [values[0], values[1] || values[0], values[2] || values[0], values[3] || values[1] || values[0]];
        const pixels = edges.map((value, index) => value.endsWith("%")
          ? parseFloat(value) / 100 * (index % 2 ? bounds.width : bounds.height) : parseFloat(value));
        if (pixels.every(Number.isFinite)) {
          box.top = Math.max(box.top, bounds.top + pixels[0]); box.right = Math.min(box.right, bounds.right - pixels[1]);
          box.bottom = Math.min(box.bottom, bounds.bottom - pixels[2]); box.left = Math.max(box.left, bounds.left + pixels[3]);
        }
      }
      if (box.left >= box.right || box.top >= box.bottom) return false;
    }
    return true;
  }

  function disconnect() {
    clearTimeout(timer); timer = null;
    clearTimeout(wakeTimer); wakeTimer = null;
    clearTimeout(retryTimer); retryTimer = null;
    clearInterval(countdownTimer); countdownTimer = null;
    observer?.disconnect(); observer = null; observedRoots = new WeakSet();
    clearInterval(positionTimer); positionTimer = null; scrollers.clear();
    document.removeEventListener("scroll", schedule, true);
    document.removeEventListener("visibilitychange", visibilityChanged);
    removeEventListener("scroll", schedule, true);
    removeEventListener("resize", schedule);
    removeEventListener("load", schedule, true);
    globalThis.visualViewport?.removeEventListener("scroll", schedule);
    globalThis.visualViewport?.removeEventListener("resize", schedule);
  }
  function stop(phase = "stopped", error = null) {
    generation += 1;
    disconnect();
    state.active = false; state.scanning = false; state.phase = phase; state.error = error; state.retryAt = 0; dirty = false; paint();
  }
  // A section link or a rewritten identical address keeps the page; "#/path" is a real route in some apps.
  // Перехід до розділу чи та сама адреса не змінюють сторінку; "#/шлях" у деяких застосунках є переходом.
  function routeOf(address) {
    const url = new URL(address, location.href);
    if (!/^#[!/]/.test(url.hash)) url.hash = "";
    return url.href;
  }
  function navigationChanged(event) {
    if (!state.active) return;
    const next = event.type === "navigate" && event.destination?.url || location.href;
    if (event.type === "navigate" && (typeof event.downloadRequest === "string" || !/^https?:/.test(next))) return;
    if (event.type === "pagehide" || routeOf(next) !== pageURL) stop();
  }
  addEventListener("popstate", navigationChanged);
  addEventListener("hashchange", navigationChanged);
  addEventListener("pagehide", navigationChanged);
  globalThis.navigation?.addEventListener("navigate", navigationChanged);

  // Preserve complete sentences where possible; never cut a Unicode grapheme.
  // Зберігаємо цілі речення, коли можливо; не розриваємо символи Unicode.
  function splitText(text) {
    const sentences = [...new Intl.Segmenter(undefined, {granularity: "sentence"}).segment(text)].map(item => item.segment);
    const result = []; let pending = "";
    for (const sentence of sentences) {
      const words = sentence.length <= 800 ? [sentence]
        : [...new Intl.Segmenter(undefined, {granularity: "word"}).segment(sentence)].map(item => item.segment);
      for (const word of words) {
        if (pending.length + word.length > 800 && pending) { result.push(pending); pending = ""; }
        if (word.length <= 800) pending += word;
        else for (const item of new Intl.Segmenter(undefined, {granularity: "grapheme"}).segment(word)) {
          if (pending.length + item.segment.length > 800) { result.push(pending); pending = ""; }
          pending += item.segment;
        }
      }
    }
    if (pending) result.push(pending);
    return result;
  }
  const part = original => ({original, translated: null, attempted: false});
  const value = piece => piece.translated ?? piece.original;
  const currentText = record => record.parts.map(value).join("");
  const readValue = node => node.nodeType === Node.ELEMENT_NODE ? node.value : node.nodeValue;
  const writeValue = (record, value) => { if (record.node.nodeType === Node.ELEMENT_NODE) record.node.value = value; else record.node.nodeValue = value; };
  const unchanged = record => record.node.isConnected && record.node.parentNode === record.parent && readValue(record.node) === record.current;
  function slotFor(node) {
    const parent = node.parentNode; let index = 0;
    for (let sibling = node.previousSibling; sibling; sibling = sibling.previousSibling) index += 1;
    if (!slots.has(parent)) slots.set(parent, new Map());
    const known = slots.get(parent), now = Date.now();
    const slot = known.get(index) || {requests: 0, writes: 0, usedAt: 0, changedAt: 0};
    if (now - slot.changedAt >= quietPeriod) slot.requests = slot.writes = 0;
    slot.changedAt = now; known.set(index, slot);
    return slot;
  }
  function heldUntil(record, cached) {
    const {requests, writes, usedAt, changedAt} = record.slot;
    const repeats = cached ? writes - 12 : requests - 5;
    if (record.counted || repeats < 0) return 0;
    const next = !cached && requests >= 12 ? Infinity : usedAt + 1000 * Math.min(30, 2 ** (repeats + 1));
    return Math.min(next, changedAt + quietPeriod);
  }
  function countUse(record, cached) {
    if (record.counted) return;
    record.counted = true;
    const slot = record.slot, now = Date.now();
    if (now - slot.changedAt >= quietPeriod) slot.requests = slot.writes = 0;
    slot[cached ? "writes" : "requests"] += 1; slot.usedAt = now;
  }
  // A line break in the page's source is only a space on screen. Sent as it is,
  // it would look like the end of a sentence. Preformatted text keeps its lines.
  // Перенос рядка в коді сторінки на екрані є лише пробілом, а не кінцем речення.
  function shownText({record, piece}) {
    const {node} = record, element = node.nodeType === Node.ELEMENT_NODE ? node : node.parentElement || node.getRootNode()?.host;
    if (!piece.original.includes("\n") || !element || /^(?:pre|break-spaces|preserve)/.test(getComputedStyle(element).whiteSpace)) return piece.original;
    return piece.original.replace(/[ \t\r\f]*\n[ \t\r\n\f]*/g, " ");
  }
  const cacheKey = group => JSON.stringify([target, ...group.items.map(item => item.piece.original)]);
  function remember(key, runs) {
    translations.delete(key); translations.set(key, runs);
    if (translations.size > translationLimit) translations.delete(translations.keys().next().value);
  }
  // A lost native reply must not leave the page "translating" forever.
  // Втрачена відповідь застосунку не має лишати сторінку в стані перекладу назавжди.
  function request(payload) {
    let limit;
    return Promise.race([
      browser.runtime.sendMessage({type: "native", payload}),
      new Promise(resolve => { limit = setTimeout(() => resolve({error: "timeout"}), requestLimit); })
    ]).finally(() => clearTimeout(limit));
  }
  const parentOf = element => element.assignedSlot || element.parentElement || element.getRootNode()?.host;
  function blockOf(node) {
    let element = node.assignedSlot || node.parentElement || node.getRootNode()?.host;
    while (element && getComputedStyle(element).display === "inline") element = parentOf(element);
    return element;
  }
  function* textNodes(root) {
    for (const node of root.childNodes) {
      // Include empty/element-only trees in the scan's responsiveness budget.
      // Порожні дерева й самі елементи теж враховуємо в бюджеті чутливості.
      yield scanCheckpoint;
      if (node.nodeType === Node.TEXT_NODE) yield node;
      else if (node.nodeType === Node.ELEMENT_NODE) {
        // A named submit button sends its label to the server; translating it would change the form data.
        // Кнопка з іменем надсилає свій напис на сервер; переклад змінив би дані форми.
        if (node.matches("input[type=submit][name]:not([name=''])")) { yield null; continue; }
        if (node.matches("input[type=button],input[type=submit],input[type=reset]")) { yield null; yield node; yield null; continue; }
        if (node.matches(excluded) || ["BR", "IMG", "HR", "WBR"].includes(node.tagName)) { yield null; continue; }
        if (node.shadowRoot) {
          observeRoot(node.shadowRoot);
          yield* textNodes(node.shadowRoot);
        } else if (node.localName === "slot") {
          const assigned = node.assignedNodes({flatten: true});
          yield* textNodes({childNodes: assigned.length ? assigned : node.childNodes});
        } else yield* textNodes(node);
      }
    }
  }
  function boundsFor({record, piece}) {
    if (record.node.nodeType === Node.ELEMENT_NODE) return [...record.node.getClientRects()];
    const index = record.parts.indexOf(piece);
    const offset = record.parts.slice(0, index).reduce((sum, item) => sum + value(item).length, 0);
    return rects(record.node, offset, offset + value(piece).length);
  }
  function inArea(item, visible = false) {
    const box = viewport();
    if (visible) { box.top = box.visibleTop; box.bottom = box.visibleBottom; }
    return readable(item.record.node, box) && boundsFor(item).some(rect => intersects(rect, box));
  }
  async function candidates(run) {
    const found = []; let group = null;
    let sliceStarted = performance.now();
    const yieldControl = async () => {
      await new Promise(resolve => setTimeout(resolve, 0));
      sliceStarted = performance.now();
      return run === generation && state.active;
    };
    state.block = {completed: 0, total: 0, failed: 0}; wakeAt = Infinity;
    for (const [node, record] of records) {
      if (performance.now() - sliceStarted >= 8 && !await yieldControl()) return null;
      if (unchanged(record)) continue;
      // A detached node may return: give it back its own text before forgetting it.
      // Від'єднаний вузол може повернутися: віддаємо йому власний текст, перш ніж забути.
      if (!restoreRecord(record)) state.skipped += 1;
      records.delete(node);
    }
    function flush() {
      if (!group) return;
      if (group.items.some(item => inArea(item)) && /\p{L}/u.test(group.items.map(item => item.piece.original).join(""))) {
        if (group.kind === "pending" && !group.items.some(item => item.piece.attempted)) {
          const cached = translations.has(cacheKey(group));
          const held = Math.max(...group.items.map(item => heldUntil(item.record, cached)));
          if (held > Date.now()) { wakeAt = Math.min(wakeAt, held); group = null; return; }
        }
        state.block.total += 1;
        if (group.items.every(item => item.piece.translated !== null)) state.block.completed += 1;
        else if (group.items.some(item => item.piece.failed)) state.block.failed += 1;
        else if (group.items.some(item => !item.piece.attempted)) {
          group.priority = group.items.some(item => inArea(item, true)) ? 0 : 1;
          found.push(group);
        }
      }
      group = null;
    }
    if (!document.body) return found;
    for (const node of textNodes(document.body)) {
      if (node === scanCheckpoint) {
        if (performance.now() - sliceStarted >= 8 && !await yieldControl()) return null;
        continue;
      }
      if (!node) { flush(); continue; }
      const original = readValue(node);
      if (!original) continue;
      let record = records.get(node);
      // Reject offscreen geometry before walking styles up every ancestor.
      // Відсіюємо позаекранний текст до перевірки стилів усіх його предків.
      const bounds = node.nodeType === Node.ELEMENT_NODE ? [...node.getClientRects()] : rects(node);
      if (!bounds.some(rect => intersects(rect, viewport()))) { flush(); continue; }
      // Excluded/hidden content breaks context; it is never sent as extra context.
      // Вилучений або прихований текст розриває контекст і не надсилається.
      if (!readable(node, viewport())) { flush(); continue; }
      const label = original.trim();
      if (node.parentElement?.closest("a") && /^[A-Za-z_$][\w$]*(?:\([^)]*\))?$/.test(label) && /_|[a-z][A-Z]/.test(label)) { flush(); continue; }
      const block = blockOf(node);
      if (group && group.block !== block) flush();
      if (!record) {
        // Do not retain the entire offscreen page in the restoration map.
        // Не зберігаємо всю позаекранну сторінку в карті відновлення.
        record = {node, parent: node.parentNode, original, current: original, parts: splitText(original).map(part), slot: slotFor(node), counted: false};
        records.set(node, record);
      }
      for (const piece of record.parts) {
        const kind = piece.failed ? "failed" : piece.translated !== null ? "translated" : "pending";
        if (group && (group.kind !== kind || group.root !== node.getRootNode() || group.length + piece.original.length > 800 || group.items.length >= 64)) flush();
        if (!group) group = {block, kind, root: node.getRootNode(), items: [], length: 0};
        group.items.push({record, piece}); group.length += piece.original.length;
      }
    }
    flush();
    return found.sort((a, b) => a.priority - b.priority);
  }
  function eligible(group) {
    return group.items.every(({record}) => unchanged(record) && readable(record.node, viewport())) &&
      group.items.some(item => inArea(item));
  }

  // Returns whether the node still held our text; later website edits are never overwritten.
  // Повертає, чи вузол досі містив наш текст; пізніші зміни сайту не перезаписуємо.
  function restoreRecord(record) {
    if (readValue(record.node) !== record.current) return false;
    if (record.current !== record.original) writeValue(record, record.original);
    return true;
  }
  function restore() {
    stop("idle");
    for (const record of records.values()) restoreRecord(record);
    records = new Map(); state = initialState(); paint();
  }
  function schedule(event) {
    if (!state.active) return;
    if (["scroll", "resize"].includes(event?.type)) indicatorDismissed = false;
    dirty = true; paint();
    if (state.phase === "waiting" || document.hidden) return;
    if (timer !== null) return;
    timer = setTimeout(() => { timer = null; void pump(); }, 100);
  }
  function visibilityChanged() { if (!document.hidden && dirty) schedule(); }
  function pauseForLimit(response) {
    const supplied = response.retryAfter;
    const delay = typeof supplied === "number" && Number.isFinite(supplied) && supplied >= 0
      ? Math.max(2, supplied) : 15 * 2 ** state.retryAttempt;
    // Bound interactive waits and retries; a daily quota needs user attention.
    // Обмежуємо очікування й повтори; денний ліміт потребує уваги користувача.
    if (state.retryAttempt >= 3 || delay > 90) return false;
    clearTimeout(timer); timer = null;
    state.retryAttempt += 1; state.retryAt = Date.now() + delay * 1000; waitSeconds = Math.ceil(delay);
    state.phase = "waiting"; paint();
    countdownTimer = setInterval(paint, 250);
    retryTimer = setTimeout(() => {
      retryTimer = null; clearInterval(countdownTimer); countdownTimer = null;
      if (!state.active || routeOf(location.href) !== pageURL) { stop(); return; }
      state.phase = "done"; state.retryAt = 0; void pump();
    }, delay * 1000);
    return true;
  }
  async function pump() {
    if (!state.active || ["running", "waiting"].includes(state.phase)) return;
    if (routeOf(location.href) !== pageURL) { stop(); return; }
    if (document.hidden) {
      // Nothing is sent from a background tab; becoming visible resumes the work.
      // З фонової вкладки нічого не надсилаємо; робота продовжиться, коли її відкриють.
      dirty = true; if (state.phase === "idle") state.phase = "empty";
      paint(); return;
    }
    const run = generation;
    state.phase = "running"; state.scanning = true; dirty = false; paint();
    try {
      const queue = await candidates(run);
      if (!queue || run !== generation || !state.active) return;
      state.scanning = false;
      paint();
      let workStarted = performance.now(), sent = false;
      for (const group of queue) {
        // Cached/local responses can resolve in one microtask chain; yield before more layout work.
        // Кешовані й локальні відповіді можуть надійти без паузи; повертаємо керування перед наступною роботою.
        if (performance.now() - workStarted >= 8) {
          await new Promise(resolve => setTimeout(resolve, 0));
          workStarted = performance.now();
        }
        // Constantly changing pages keep "dirty" set: send at least one unit before every new scan.
        // На сторінках із постійними змінами надсилаємо хоча б один фрагмент перед новою перевіркою.
        if (dirty && sent || document.hidden) break;
        if (run !== generation) return;
        if (routeOf(location.href) !== pageURL) { stop(); return; }
        if (group.items.every(item => item.piece.attempted) || !eligible(group)) continue;
        for (const {piece} of group.items) piece.attempted = true;
        state.total += 1;
        const runs = group.items.map(shownText), source = runs.join("");
        const key = cacheKey(group), cached = translations.get(key);
        for (const {record} of group.items) countUse(record, cached !== undefined);
        let response;
        if (cached) response = {text: cached.join(""), runs: cached, preserved: true};
        else try {
          sent = true;
          response = await request({operation: "translate", text: source, ...(runs.length > 1 ? {runs} : {}), target, useFallback: state.usingFallback, fallbackRequests: state.fallbackRequests});
        } catch { response = {error: "native"}; }
        if (run !== generation) return;
        if (routeOf(location.href) !== pageURL) { stop(); return; }
        if (Number.isInteger(response?.fallbackRequests)) state.fallbackRequests = Math.max(0, Math.min(20, response.fallbackRequests));
        if (response?.preserved !== true) {
          state.local = response?.local === true;
          if (state.local) state.missingLanguage = null;
          if (typeof response?.usingFallback === "boolean") { state.usingFallback = response.usingFallback; state.fallbackProvider = response.usingFallback ? (response.provider || "") : ""; }
        }
        const translatedRuns = group.items.length === 1 && typeof response?.text === "string"
          ? [source.match(/^\s*/)[0] + response.text.trim() + source.match(/\s*$/)[0]] : response?.runs;
        const valid = Array.isArray(translatedRuns) && translatedRuns.length === group.items.length &&
          translatedRuns.every((text, index) => typeof text === "string" && text.length <= Math.max(64, group.items[index].piece.original.length * 8) &&
            (!/[\p{L}\p{N}]/u.test(group.items[index].piece.original) || /[\p{L}\p{N}]/u.test(text))) && translatedRuns.join("").trim();
        if (!response || response.error || !valid) {
          const error = response?.error || "translation";
          state.providerErrors = Array.isArray(response?.providerErrors) ? response.providerErrors.filter(route => typeof route?.provider === "string" && typeof route?.error === "string").slice(0, 2) : [];
          const missing = response?.missingLanguage;
          if (["source", "target", "title", "platform"].every(key => typeof missing?.[key] === "string")) state.missingLanguage = missing;
          if (error === "rateLimited" && pauseForLimit(response)) {
            for (const {piece} of group.items) piece.attempted = false;
            state.total -= 1;
            return;
          }
          state.failed += 1; for (const {piece} of group.items) piece.failed = true; state.block.failed += 1; paint();
          if (error !== "translation" && error !== "request") { stop("error", error); return; }
          continue;
        }
        state.providerErrors = [];
        remember(key, translatedRuns);
        if (response?.preserved !== true) state.retryAttempt = 0;
        if (eligible(group)) {
          for (let index = 0; index < group.items.length; index++) {
            const {piece} = group.items[index];
            const original = piece.original;
            piece.translated = original.trim() ? original.match(/^\s*/)[0] + translatedRuns[index].trim() + original.match(/\s*$/)[0] : original;
          }
          for (const record of new Set(group.items.map(item => item.record))) {
            record.current = currentText(record); writeValue(record, record.current);
          }
          state.completed += 1; state.block.completed += 1; paint();
        } else {
          for (const {piece} of group.items) piece.attempted = false;
          state.total -= 1;
        }
      }
      if (run === generation) {
        state.phase = state.total ? "done" : "empty";
        // Layout can expose more text even without a scroll event.
        // Зміна розміру перекладу може відкрити новий текст без прокручування.
        paint();
        if (queue.length || dirty) schedule();
        clearTimeout(wakeTimer);
        if (wakeAt !== Infinity) wakeTimer = setTimeout(schedule, Math.max(0, wakeAt - Date.now()));
      }
    } catch { if (run === generation) stop("error", "native"); }
  }
  function start(language, uiLanguage) {
    const route = routeOf(location.href);
    if (state.phase !== "idle" && target === language && pageURL === route) {
      // Continue the same page and language: finished fragments are neither lost nor sent again.
      // Продовжуємо ту саму сторінку й мову: готові фрагменти не втрачаються й не надсилаються знову.
      generation += 1; disconnect(); state.total = state.completed; state.scanning = false;
      state.failed = 0; state.error = null; state.providerErrors = []; state.missingLanguage = null; state.manualDownload = false; state.retryAttempt = 0; state.phase = "done";
      for (const record of records.values()) for (const piece of record.parts) {
        if (piece.translated === null) { piece.failed = false; piece.attempted = false; }
      }
    } else restore();
    target = language; pageURL = route; state.active = true; indicatorDismissed = false;
    if (Object.hasOwn(strings, uiLanguage)) interfaceLanguage = uiLanguage;
    observer = new MutationObserver(changes => {
      if (changes.some(change => !indicator?.contains(change.target) &&
          !(change.type === "childList" && [...change.addedNodes, ...change.removedNodes].every(node => node === indicator)) &&
          (change.type !== "characterData" || records.get(change.target)?.current !== change.target.nodeValue))) schedule();
    });
    observer.observe(document.documentElement, observed);
    document.addEventListener("visibilitychange", visibilityChanged);
    document.addEventListener("scroll", schedule, {capture: true, passive: true});
    addEventListener("scroll", schedule, {capture: true, passive: true});
    addEventListener("resize", schedule, {passive: true});
    addEventListener("load", schedule, true);
    globalThis.visualViewport?.addEventListener("scroll", schedule, {passive: true});
    globalThis.visualViewport?.addEventListener("resize", schedule, {passive: true});
    positionKey = positions();
    // Safari may coalesce scroll events; checking offsets never sends text by itself.
    // Safari може об’єднувати події прокручування; перевірка позиції сама не надсилає текст.
    positionTimer = setInterval(() => {
      if (document.hidden) return;
      const next = positions();
      if (next !== positionKey) { positionKey = next; schedule({type: "scroll"}); }
    }, 300);
    void pump();
  }
  function onMessage(message) {
    if (message?.type !== "page-v2") return;
    if (message.operation === "start" && typeof message.target === "string") {
      // Changed provider settings make earlier translations stale.
      // Після зміни налаштувань сервісу попередні переклади вже не підходять.
      if (typeof message.source === "string" && message.source !== translationSource) { translations.clear(); translationSource = message.source; }
      if (Number.isFinite(message.timeout) && message.timeout > 0) requestLimit = message.timeout * 1000;
      start(message.target, message.language);
    }
    if (message.operation === "restore") restore();
    if (message.operation === "stop" && state.active) stop();
    return Promise.resolve(status());
  }
  browser.runtime.onMessage.addListener(onMessage);
})();
