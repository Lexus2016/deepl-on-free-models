/* Reversible, viewport-driven translation in Safari's isolated extension world.
   Зворотний переклад області екрана в ізольованому середовищі Safari. */
(() => {
  const version = "1.0.10";
  if (globalThis.__deepLOFMPage?.version === version) return;
  globalThis.__deepLOFMPage?.dispose?.();
  const excluded = "script,style,noscript,textarea,input:not([type=button],[type=submit],[type=reset]),select,option,pre,code,kbd,samp,svg,math,iframe,canvas,video,audio,object,embed,[contenteditable]:not([contenteditable='false']),[translate='no'],[aria-hidden='true'],.notranslate,template";
  let generation = 0, timer = null, observer = null, positionTimer = null, retryTimer = null, countdownTimer = null, target, pageURL, indicator = null, indicatorText = null, indicatorMeter = null;
  let interfaceLanguage = navigator.language.startsWith("uk") ? "uk" : "en", positionKey = "", dirty = false;
  let indicatorDismissed = false, indicatorRetry = null, indicatorClose = null;
  const scrollers = new Set();
  const scanCheckpoint = Symbol("scan-checkpoint");
  let records = new Map();
  let observedRoots = new WeakSet();
  function observeRoot(root) {
    if (!observer || observedRoots.has(root)) return;
    observer.observe(root, {subtree: true, childList: true, characterData: true, attributes: true});
    observedRoots.add(root);
  }
  const initialState = () => ({phase: "idle", active: false, scanning: false, local: false, usingFallback: false, fallbackRequests: 0, fallbackProvider: "", completed: 0, total: 0, skipped: 0, failed: 0, error: null, providerErrors: [], retryAttempt: 0, retryAt: 0, block: {completed: 0, total: 0, failed: 0}});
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
      indicatorText = document.createElement("span"); indicatorMeter = document.createElement("progress");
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
      actions.append(indicatorRetry, indicatorClose); content.append(indicatorText, indicatorMeter);
      card.append(content, actions); shadow.append(style, card);
      document.documentElement.append(indicator);
    }
    const uk = interfaceLanguage === "uk", {completed, total, failed} = state.block;
    // Hide completed areas without stopping observation or losing unfinished work.
    // Ховаємо завершені області, не зупиняючи спостереження й не втрачаючи незавершений текст.
    const settled = state.active && !dirty && !state.scanning && ["done", "empty"].includes(state.phase) && !failed && completed >= total;
    const display = indicatorDismissed || settled ? "none" : "block";
    if (indicator.style.getPropertyValue("display") !== display) indicator.style.setProperty("display", display, "important");
    const retryHidden = ["running", "waiting"].includes(state.phase) || !(state.phase === "error" || failed > 0);
    if (indicatorRetry.hidden !== retryHidden) indicatorRetry.hidden = retryHidden;
    const retryLabel = uk ? "Повторити" : "Retry", closeLabel = uk ? "Приховати плашку перекладу" : "Hide translation progress";
    if (indicatorRetry.textContent !== retryLabel) indicatorRetry.textContent = retryLabel;
    if (indicatorClose.getAttribute("aria-label") !== closeLabel) {
      indicatorClose.setAttribute("aria-label", closeLabel); indicatorClose.title = closeLabel;
    }
    let text;
    if (state.phase === "waiting") {
      const seconds = Math.max(0, Math.ceil((state.retryAt - Date.now()) / 1000));
      text = uk ? `Ліміт запитів. Продовжу через ${seconds} с. Спроба ${state.retryAttempt} із 3.`
        : `Request limit reached. Continuing in ${seconds}s. Attempt ${state.retryAttempt} of 3.`;
    } else if (state.phase === "error") {
      const errors = uk
        ? {rateLimited: "Досягнуто ліміту сервісу. Зачекайте й запустіть переклад знову.", setup: "Перевірте налаштування сервісу в DeepL-oFM.", connection: "Немає з’єднання із сервісом перекладу."}
        : {rateLimited: "Provider limit reached. Wait and start again.", setup: "Check provider settings in DeepL-oFM.", connection: "Cannot connect to the translation provider."};
      text = errors[state.error] || (uk ? "Переклад зупинено через помилку. Натисніть «Повторити»." : "Translation stopped after an error. Press Retry.");
    } else if (!state.active) text = uk ? "Переклад зупинено" : "Translation stopped";
    else if (dirty || state.scanning) text = uk ? "Перевіряю текст у цій області…" : "Checking text in this area…";
    else if (!total) text = uk ? "Тут немає тексту для перекладу" : "No text to translate in this area";
    else text = (state.phase === "running" ? (uk ? "Перекладаю цю область: " : "Translating this area: ") : (uk ? "Ця область: " : "This area: "))
      + completed + (uk ? " із " : " of ") + total
      + (state.phase !== "running" && state.active ? (uk ? ". Прокручуйте далі." : ". Scroll to continue.") : "");
    if (state.local) text += uk ? " Переклад Apple на пристрої." : " Apple translation on device.";
    else if (state.usingFallback) text += (uk ? " Резервний сервіс" : " Backup provider") + (state.fallbackProvider ? ": " + state.fallbackProvider : "") + ".";
    if (failed) text += uk ? ` Не вдалося: ${failed}.` : ` Failed: ${failed}.`;
    if (["error", "waiting"].includes(state.phase)) {
      const reasons = uk ? {rateLimited: "ліміт запитів", translation: "не вдалося перевірити переклад", setup: "перевірте налаштування", connection: "немає з’єднання"}
        : {rateLimited: "request limit", translation: "translation could not be validated", setup: "check settings", connection: "connection unavailable"};
      for (const route of state.providerErrors) text += ` ${route.provider}: ${reasons[route.error] || (uk ? "помилка сервісу" : "provider error")}.`;
    }
    if (indicatorText.textContent !== text) indicatorText.textContent = text;
    if (indicator.getAttribute("aria-label") !== text) indicator.setAttribute("aria-label", text);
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
    clearTimeout(retryTimer); retryTimer = null;
    clearInterval(countdownTimer); countdownTimer = null;
    observer?.disconnect(); observer = null; observedRoots = new WeakSet();
    clearInterval(positionTimer); positionTimer = null; scrollers.clear();
    document.removeEventListener("scroll", schedule, true);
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
  function navigationChanged() { if (state.active) stop(); }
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
    state.block = {completed: 0, total: 0, failed: 0};
    for (const [node, record] of records) {
      if (performance.now() - sliceStarted >= 8 && !await yieldControl()) return null;
      if (!unchanged(record)) { records.delete(node); state.skipped += 1; }
    }
    function flush() {
      if (!group) return;
      if (group.items.some(item => inArea(item)) && /\p{L}/u.test(group.items.map(item => item.piece.original).join(""))) {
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
      if (!record) {
        // Reject offscreen geometry before walking styles up every ancestor.
        // Відсіюємо позаекранний текст до перевірки стилів усіх його предків.
        const bounds = node.nodeType === Node.ELEMENT_NODE ? [...node.getClientRects()] : rects(node);
        if (!bounds.some(rect => intersects(rect, viewport()))) { flush(); continue; }
      }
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
        record = {node, parent: node.parentNode, original, current: original, parts: splitText(original).map(part)};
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

  function restore() {
    stop("idle");
    for (const record of records.values()) {
      if (unchanged(record)) writeValue(record, record.original);
    }
    records = new Map(); state = initialState(); paint();
  }
  function schedule(event) {
    if (!state.active) return;
    if (["scroll", "resize"].includes(event?.type)) indicatorDismissed = false;
    dirty = true; paint();
    if (state.phase === "waiting") return;
    if (timer !== null) return;
    timer = setTimeout(() => { timer = null; void pump(); }, 100);
  }
  function pauseForLimit(response) {
    const supplied = response.retryAfter;
    const delay = typeof supplied === "number" && Number.isFinite(supplied) && supplied >= 0
      ? Math.max(2, supplied) : 15 * 2 ** state.retryAttempt;
    // Bound interactive waits and retries; a daily quota needs user attention.
    // Обмежуємо очікування й повтори; денний ліміт потребує уваги користувача.
    if (state.retryAttempt >= 3 || delay > 90) return false;
    clearTimeout(timer); timer = null;
    state.retryAttempt += 1; state.retryAt = Date.now() + delay * 1000;
    state.phase = "waiting"; paint();
    countdownTimer = setInterval(paint, 250);
    retryTimer = setTimeout(() => {
      retryTimer = null; clearInterval(countdownTimer); countdownTimer = null;
      if (!state.active || location.href !== pageURL) { stop(); return; }
      state.phase = "done"; state.retryAt = 0; void pump();
    }, delay * 1000);
    return true;
  }
  async function pump() {
    if (!state.active || ["running", "waiting"].includes(state.phase)) return;
    if (location.href !== pageURL) { stop(); return; }
    const run = generation;
    state.phase = "running"; state.scanning = true; dirty = false; paint();
    try {
      const queue = await candidates(run);
      if (!queue || run !== generation || !state.active) return;
      state.scanning = false;
      paint();
      let workStarted = performance.now();
      for (const group of queue) {
        // Cached/local responses can resolve in one microtask chain; yield before more layout work.
        // Кешовані й локальні відповіді можуть надійти без паузи; повертаємо керування перед наступною роботою.
        if (performance.now() - workStarted >= 8) {
          await new Promise(resolve => setTimeout(resolve, 0));
          workStarted = performance.now();
        }
        if (dirty) break;
        if (run !== generation) return;
        if (location.href !== pageURL) { stop(); return; }
        if (group.items.every(item => item.piece.attempted) || !eligible(group)) continue;
        for (const {piece} of group.items) piece.attempted = true;
        state.total += 1;
        const source = group.items.map(item => item.piece.original).join("");
        let response;
        try {
          response = await browser.runtime.sendMessage({type: "native", payload: {operation: "translate", text: source, ...(group.items.length > 1 ? {runs: group.items.map(item => item.piece.original)} : {}), target, useFallback: state.usingFallback, fallbackRequests: state.fallbackRequests}});
        } catch { response = {error: "native"}; }
        if (run !== generation) return;
        if (location.href !== pageURL) { stop(); return; }
        if (Number.isInteger(response?.fallbackRequests)) state.fallbackRequests = Math.max(0, Math.min(20, response.fallbackRequests));
        if (response?.preserved !== true) {
          state.local = response?.local === true;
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
      }
    } catch { if (run === generation) stop("error", "native"); }
  }
  function start(language, uiLanguage) {
    const resume = (state.phase === "error" || (state.failed > 0 && ["done", "stopped"].includes(state.phase))) && target === language && pageURL === location.href;
    if (resume) {
      disconnect(); state.total = Math.max(state.completed, state.total - state.failed);
      state.failed = 0; state.error = null; state.providerErrors = []; state.retryAttempt = 0; state.phase = "done";
      for (const record of records.values()) for (const piece of record.parts) {
        if (piece.failed) { piece.failed = false; piece.attempted = false; }
      }
    } else restore();
    target = language; pageURL = location.href; state.active = true; indicatorDismissed = false;
    if (["uk", "en"].includes(uiLanguage)) interfaceLanguage = uiLanguage;
    observer = new MutationObserver(changes => {
      if (changes.some(change => !indicator?.contains(change.target) &&
          !(change.type === "childList" && [...change.addedNodes, ...change.removedNodes].every(node => node === indicator)) &&
          (change.type !== "characterData" || records.get(change.target)?.current !== change.target.nodeValue))) schedule();
    });
    observer.observe(document.documentElement, {subtree: true, childList: true, characterData: true, attributes: true,
      attributeFilter: ["hidden", "style", "class", "open", "aria-hidden", "translate", "contenteditable"]});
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
    if (message.operation === "start" && typeof message.target === "string") start(message.target, message.language);
    if (message.operation === "restore") restore();
    if (message.operation === "stop" && state.active) stop();
    return Promise.resolve(status());
  }
  browser.runtime.onMessage.addListener(onMessage);
})();
