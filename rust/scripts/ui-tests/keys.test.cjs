// Run with: node --test rust/scripts/ui-tests/*.test.cjs
"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");

const { appShortcut, comboFromEvent, comboIsValid, sameCombo } = require("../../ui/keys.js");

const press = (key, code, modifiers = {}) => ({
  key,
  code,
  ctrlKey: !!modifiers.ctrl,
  altKey: !!modifiers.alt,
  shiftKey: !!modifiers.shift,
  metaKey: !!modifiers.meta,
});
const ctrl = { ctrl: true };
const ctrlAlt = { ctrl: true, alt: true };
const ctrlShift = { ctrl: true, shift: true };

test("the recorder stores the names the core can register", () => {
  const cases = [
    ["t", "KeyT", "t"],
    ["е", "KeyT", "t"], // Ukrainian layout
    ["€", "KeyE", "e"], // AltGr character
    ["a", "KeyQ", "a"], // AZERTY: Windows registers the letter
    ["&", "Digit1", "1"],
    ["ArrowUp", "ArrowUp", "up"],
    ["ArrowLeft", "ArrowLeft", "left"],
    [" ", "Space", "space"],
    ["PageDown", "PageDown", "pagedown"],
    ["F12", "F12", "f12"],
    ["F24", "F24", "f24"],
    ["б", "Comma", ","],
  ];
  for (const [key, code, expected] of cases) {
    assert.deepEqual(comboFromEvent(press(key, code, ctrlAlt)), {
      key: expected,
      ctrl: true,
      alt: true,
      shift: false,
      meta: false,
    });
  }
});

test("keys the core cannot register are reported as unusable", () => {
  for (const code of ["Numpad1", "NumpadEnter", "IntlBackslash", "MediaPlayPause", "F25", ""]) {
    assert.equal(comboFromEvent(press("Unidentified", code, ctrlAlt)).key, "", code);
  }
});

test("punctuation counts only where Windows binds the same character", () => {
  const cases = [
    [";", "Semicolon", ";"], // US
    [":", "Semicolon", ";"], // US with Shift
    ["\\", "Backslash", "\\"],
    ["ж", "Semicolon", ";"], // Ukrainian
    ["λ", "Quote", "'"], // Greek letter
    ["ö", "Semicolon", ""], // German: would register "Ü"
    ["Ö", "Semicolon", ""],
    ["-", "Slash", ""], // German "-"
    ["ù", "Quote", ""], // French
    ["Dead", "Equal", ""],
    ["#", "Backslash", ""],
  ];
  for (const [key, code, expected] of cases) {
    assert.equal(comboFromEvent(press(key, code, ctrlAlt)).key, expected, key + " on " + code);
  }
  // Dvorak has "w" on the US comma key: Ctrl+W must not open Settings.
  assert.equal(appShortcut(press("w", "Comma", ctrl)), "");
});

test("a shortcut needs Ctrl or Alt, like KeyCombo::is_valid", () => {
  const valid = (modifiers) => comboIsValid(comboFromEvent(press("k", "KeyK", modifiers)));
  assert.equal(valid({ ctrl: true }), true);
  assert.equal(valid({ alt: true, shift: true }), true);
  assert.equal(valid({ shift: true }), false);
  assert.equal(valid({ meta: true }), false);
  assert.equal(valid({}), false);
});

test("equal combinations are recognised", () => {
  const first = comboFromEvent(press("k", "KeyK", ctrlAlt));
  assert.equal(sameCombo(first, comboFromEvent(press("л", "KeyK", ctrlAlt))), true);
  assert.equal(sameCombo(first, comboFromEvent(press("k", "KeyK", ctrl))), false);
});

test("in-app shortcuts work on Latin and Cyrillic layouts", () => {
  const cases = [
    ["n", "т", "KeyN", ctrl, "new"],
    ["o", "щ", "KeyO", ctrl, "open"],
    ["s", "і", "KeyS", ctrl, "save"],
    ["C", "С", "KeyC", ctrlShift, "copyTranslation"],
    ["S", "І", "KeyS", ctrlShift, "swap"],
    [",", "б", "Comma", ctrl, "settings"],
    ["Enter", "Enter", "Enter", ctrl, "run"],
  ];
  for (const [latin, cyrillic, code, modifiers, action] of cases) {
    assert.equal(appShortcut(press(latin, code, modifiers)), action);
    assert.equal(appShortcut(press(cyrillic, code, modifiers)), action);
  }
});

test("editing shortcuts and AltGr characters are left alone", () => {
  for (const letter of ["a", "c", "v", "x", "y", "z"]) {
    assert.equal(appShortcut(press(letter, "Key" + letter.toUpperCase(), ctrl)), "", letter);
  }
  // Polish "Ś" is AltGr+Shift+S, which Windows reports as Ctrl+Alt+Shift.
  assert.equal(appShortcut(press("Ś", "KeyS", { ctrl: true, alt: true, shift: true })), "");
  assert.equal(appShortcut(press("n", "KeyN")), "");
});
