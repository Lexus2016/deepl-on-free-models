/* ==========================================================================
   DeepL-oFM — keyboard helpers without DOM access.

   Shared by app.js and the Node tests (rust/scripts/ui-tests). The key names
   are the ones `code_for` in crates/platform/src/hotkeys.rs can register.
   ========================================================================== */
(function (root) {
  "use strict";

  const NAMED_KEYS = {
    Space: "space",
    Tab: "tab",
    Enter: "enter",
    Escape: "escape",
    Backspace: "backspace",
    Delete: "delete",
    Insert: "insert",
    Home: "home",
    End: "end",
    PageUp: "pageup",
    PageDown: "pagedown",
    ArrowLeft: "left",
    ArrowUp: "up",
    ArrowRight: "right",
    ArrowDown: "down",
    PrintScreen: "printscreen",
    ContextMenu: "menu",
    Pause: "pause",
  };

  /* Physical key: its characters on a US layout, plain and with Shift. */
  const PUNCTUATION = {
    Minus: "-_",
    Equal: "=+",
    BracketLeft: "[{",
    BracketRight: "]}",
    Backslash: "\\|",
    Semicolon: ";:",
    Quote: "'\"",
    Backquote: "`~",
    Comma: ",<",
    Period: ".>",
    Slash: "/?",
  };

  /**
   * Latin letter of a key press, or "".
   *
   * A Latin layout reports the letter in `key`, and Windows registers shortcuts
   * by that letter, so AZERTY and Dvorak stay correct. Other layouts (and AltGr
   * characters such as "€") fall back to the physical key.
   */
  function latinLetter(event) {
    const key = String(event.key || "");
    if (/^[a-z]$/i.test(key)) return key.toLowerCase();
    const match = /^Key([A-Z])$/.exec(event.code || "");
    return match ? match[1].toLowerCase() : "";
  }

  /**
   * Punctuation name of a key press, or "".
   *
   * The core stores punctuation by its US position, but Windows binds it to
   * whatever that virtual key means on the active layout: German "Ö" sits on
   * the US ";" and would register "Ü". So the key counts only when it types the
   * US character, or when the layout is not Latin (Cyrillic, Greek), where the
   * virtual keys follow the US positions.
   */
  function punctuationKey(event) {
    const code = String(event.code || "");
    if (!Object.prototype.hasOwnProperty.call(PUNCTUATION, code)) return "";
    const key = String(event.key || "");
    const usual = key.length === 1 && PUNCTUATION[code].includes(key);
    const nonLatin = /^\p{L}$/u.test(key) && !/^\p{Script=Latin}$/u.test(key);
    return usual || nonLatin ? PUNCTUATION[code][0] : "";
  }

  /** Core key name of a key press, or "" when the core cannot register it. */
  function hotkeyKey(event) {
    const letter = latinLetter(event);
    if (letter) return letter;
    const code = String(event.code || "");
    const digit = /^Digit([0-9])$/.exec(code);
    if (digit) return digit[1];
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code.toLowerCase();
    if (Object.prototype.hasOwnProperty.call(NAMED_KEYS, code)) return NAMED_KEYS[code];
    return punctuationKey(event);
  }

  function comboFromEvent(event) {
    return {
      key: hotkeyKey(event),
      ctrl: !!event.ctrlKey,
      alt: !!event.altKey,
      shift: !!event.shiftKey,
      meta: !!event.metaKey,
    };
  }

  /** Mirrors `KeyCombo::is_valid`: a key with Ctrl or Alt. */
  function comboIsValid(combo) {
    return !!(combo && combo.key && (combo.ctrl || combo.alt));
  }

  function sameCombo(first, second) {
    return ["key", "ctrl", "alt", "shift", "meta"].every((name) => first[name] === second[name]);
  }

  /**
   * In-app Ctrl shortcut of a key press, or "".
   *
   * Alt is excluded because AltGr reports Ctrl+Alt while it types characters.
   * Ctrl+C, V, X, A, Z and Y are never claimed, so editing keeps working.
   */
  function appShortcut(event) {
    if (!(event.ctrlKey || event.metaKey) || event.altKey) return "";
    const letter = latinLetter(event);
    if (event.shiftKey) {
      if (letter === "c") return "copyTranslation";
      return letter === "s" ? "swap" : "";
    }
    if (event.key === "Enter") return "run";
    if (event.key === "," || punctuationKey(event) === ",") return "settings";
    return { n: "new", o: "open", s: "save" }[letter] || "";
  }

  const api = { appShortcut, comboFromEvent, comboIsValid, sameCombo };
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.OFM_KEYS = api;
})(typeof window === "undefined" ? globalThis : window);
