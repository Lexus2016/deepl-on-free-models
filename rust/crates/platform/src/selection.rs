//! Capture the text selected in the foreground application.
//!
//! Windows tries UI Automation text ranges first so the clipboard stays intact
//! when the active application exposes its selection. If UI Automation does
//! not expose a selection (for example in Chromium/Electron apps, PDF readers,
//! or custom controls), Windows falls back to synthesising `Ctrl+C` and
//! reading `CF_UNICODETEXT` after the clipboard sequence number updates.
//! macOS uses the system copy shortcut. Other platforms are unsupported.

use std::time::{Duration, Instant};

use ofm_config::KeyCombo;

/// Maximum captured selection length in UTF-16 code units, enforced uniformly
/// across both UI Automation and clipboard reads.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_SELECTION_UNITS: usize = 128_000;

/// Upper bound for each UI Automation connection/transaction call so an
/// unresponsive provider leaves room for the clipboard fallback.
#[cfg_attr(not(windows), allow(dead_code))]
const UIA_TIMEOUT_CAP: Duration = Duration::from_millis(250);

/// How long to wait for the user to let go of the shortcut before giving up.
#[cfg_attr(not(windows), allow(dead_code))]
const KEY_RELEASE_WAIT: Duration = Duration::from_millis(1500);

/// Least time the clipboard gets after `Ctrl+C`, whatever the UI Automation
/// pass and the wait for the keys have used up.
#[cfg_attr(not(windows), allow(dead_code))]
const CLIPBOARD_WAIT: Duration = Duration::from_millis(600);

/// Whether selected-text capture works on this platform.
pub const fn is_supported() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// Timeout budget given to the UI Automation pass.
#[cfg_attr(not(windows), allow(dead_code))]
fn uia_timeout_budget(timeout: Duration) -> Duration {
    timeout.min(UIA_TIMEOUT_CAP)
}

/// Shift, Ctrl, Alt and Win with their left and right variants.
#[cfg_attr(not(windows), allow(dead_code))]
const MODIFIER_KEYS: [u16; 11] = [
    0x10, 0xA0, 0xA1, 0x11, 0xA2, 0xA3, 0x12, 0xA4, 0xA5, 0x5B, 0x5C,
];

/// Virtual keys that must be up before `Ctrl+C` is sent: the modifiers and the
/// key of the shortcut itself.
///
/// While that key is held, its auto-repeat reaches the target application,
/// where it would replace the selected text or combine with the synthetic
/// `Ctrl`. Other keys are not looked at: a gamepad, a remote or a broken driver
/// can report one as held forever.
#[cfg_attr(not(windows), allow(dead_code))]
fn keys_to_release(shortcut: &KeyCombo) -> Vec<u16> {
    let (key, _) = crate::hotkeys::virtual_key(&shortcut.key);
    MODIFIER_KEYS
        .into_iter()
        .chain(u16::try_from(key).ok().filter(|key| *key != 0))
        .collect()
}

/// Wait until `is_down` is false for every one of `keys`; `false` when time
/// runs out.
///
/// Nothing is released on the user's behalf: a key the user still holds goes on
/// repeating, and without its modifiers it would type into the document.
#[cfg_attr(not(windows), allow(dead_code))]
fn wait_for_key_release(keys: &[u16], timeout: Duration, is_down: impl Fn(u16) -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !keys.iter().any(|key| is_down(*key)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// UTF-16 capacity of a clipboard block that `GlobalSize` reported as `bytes`.
///
/// `None` means the block is too small to hold even one UTF-16 code unit, so
/// it cannot contain a `CF_UNICODETEXT` string and must not be read.
#[cfg_attr(not(windows), allow(dead_code))]
fn clipboard_capacity(bytes: usize) -> Option<usize> {
    let units = bytes / std::mem::size_of::<u16>();
    (units > 0).then_some(units)
}

/// Number of UTF-16 units before the first NUL in a bounded clipboard block.
///
/// `units` covers exactly the memory the clipboard owner allocated (its length
/// is `GlobalSize` divided by two), so a hostile or buggy owner that omits the
/// terminating NUL cannot make the scan walk past the allocation: the length
/// is clamped to the block instead.  A normal NUL-terminated clipboard string
/// stops at its terminator.
#[cfg_attr(not(windows), allow(dead_code))]
fn utf16_text_length(units: &[u16]) -> usize {
    units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len())
}

/// Length of the UTF-16 text prefix, or `None` when it exceeds `max_units`.
#[cfg_attr(not(windows), allow(dead_code))]
fn bounded_utf16_text_length(units: &[u16], max_units: usize) -> Option<usize> {
    let scan_limit = units.len().min(max_units.saturating_add(1));
    let length = utf16_text_length(&units[..scan_limit]);
    (length <= max_units).then_some(length)
}

/// Window classes where synthetic `Ctrl+C` can send `SIGINT` to a running
/// process rather than copying a selection.
///
/// Windows Terminal and modern Windows Console still work through the UI
/// Automation pass that runs before the clipboard fallback.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_terminal_window_class(class_name: &str) -> bool {
    const TERMINAL_CLASSES: &[&str] = &[
        "ConsoleWindowClass",
        "CASCADIA_HOSTING_WINDOW_CLASS",
        "mintty",
        "VirtualConsoleClass",
        "PuTTY",
        "KiTTY",
        "Alacritty",
        "org.wezfurlong.wezterm",
        "Ghostty",
    ];
    TERMINAL_CLASSES
        .iter()
        .any(|candidate| class_name.eq_ignore_ascii_case(candidate))
}

/// Return the text selected in the foreground window, or `None`.
///
/// Call off the UI thread. On Windows this tries UI Automation within `timeout`
/// first and falls back to `Ctrl+C` + clipboard once the keys of `shortcut` are
/// up; macOS uses `Cmd+C` and waits for the pasteboard update.
pub fn capture(timeout: Duration, shortcut: &KeyCombo) -> Option<String> {
    #[cfg(windows)]
    {
        windows_impl::capture(timeout, &keys_to_release(shortcut))
    }
    #[cfg(target_os = "macos")]
    {
        let _ = shortcut;
        macos_impl::capture(timeout)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (timeout, shortcut);
        unsupported::log_once();
        None
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod unsupported {
    use std::sync::Once;

    static LOGGED: Once = Once::new();

    pub(super) fn log_once() {
        LOGGED.call_once(|| {
            log::info!("selected-text capture is not supported on this platform");
        });
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use crate::hotkeys::CaptureGate;
    use windows::Win32::Foundation::{HGLOBAL, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, IUIAutomationTextPattern, UIA_TextPatternId,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_C, VK_CONTROL,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
        GUITHREADINFO,
    };

    use super::{
        bounded_utf16_text_length, clipboard_capacity, is_terminal_window_class,
        uia_timeout_budget, wait_for_key_release, CLIPBOARD_WAIT, KEY_RELEASE_WAIT,
        MAX_SELECTION_UNITS,
    };

    /// Clipboard format for NUL-terminated UTF-16 text.
    const CF_UNICODETEXT: u32 = 13;

    const MAX_SELECTION: i32 = MAX_SELECTION_UNITS as i32;

    /// Serialises capture attempts so overlapping triggers cannot interleave
    /// synthetic input or race on clipboard sequence numbers.
    static CAPTURE_GATE: CaptureGate = CaptureGate::new();

    /// Opens the gate again on every return path.
    struct GateGuard(Instant);

    impl Drop for GateGuard {
        fn drop(&mut self) {
            CAPTURE_GATE.leave(self.0);
        }
    }

    enum UiaOutcome {
        /// UI Automation returned selected text without touching the clipboard.
        Captured(String),
        /// Hard stop: password field, focus change mid-read, or oversized
        /// selection. Never fall back to `Ctrl+C` in these cases.
        Abort,
        /// UI Automation did not expose a selection; safe to try `Ctrl+C`.
        Fallback,
    }

    enum ClipboardRead {
        Text(String),
        TooLarge,
        Unavailable,
    }

    struct ComSession;

    impl Drop for ComSession {
        fn drop(&mut self) {
            // SAFETY: A successful CoInitializeEx on this thread is paired here.
            unsafe { CoUninitialize() };
        }
    }

    struct ClipboardGuard;

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            // SAFETY: Constructed only after a successful `OpenClipboard(None)`.
            let _ = unsafe { CloseClipboard() };
        }
    }

    struct GlobalLockGuard(HGLOBAL);

    impl Drop for GlobalLockGuard {
        fn drop(&mut self) {
            // SAFETY: Constructed only after `GlobalLock` returned non-null.
            let _ = unsafe { GlobalUnlock(self.0) };
        }
    }

    /// Ensures a synthetically pressed key is released even on early return.
    struct KeyReleaseGuard {
        key: VIRTUAL_KEY,
        armed: bool,
    }

    impl KeyReleaseGuard {
        fn arm(key: VIRTUAL_KEY) -> Self {
            Self { key, armed: true }
        }

        fn release_now(mut self) -> bool {
            if send_key(self.key, true) {
                self.armed = false;
                true
            } else {
                // Keep `armed = true` so Drop makes one final release attempt.
                false
            }
        }
    }

    impl Drop for KeyReleaseGuard {
        fn drop(&mut self) {
            if self.armed {
                let _ = send_key(self.key, true);
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct FocusSnapshot {
        foreground: HWND,
        focused_child: HWND,
    }

    fn capture_focus_snapshot() -> Option<FocusSnapshot> {
        // SAFETY: `GetForegroundWindow` takes no arguments and has no preconditions.
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.0.is_null() {
            return None;
        }
        let thread_id = unsafe { GetWindowThreadProcessId(foreground, None) };
        let focused_child = if thread_id != 0 {
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: `cbSize` is initialised to `size_of::<GUITHREADINFO>()`,
            // as required by `GetGUIThreadInfo`.
            if unsafe { GetGUIThreadInfo(thread_id, &mut info) }.is_ok() {
                info.hwndFocus
            } else {
                HWND::default()
            }
        } else {
            HWND::default()
        };
        Some(FocusSnapshot {
            foreground,
            focused_child,
        })
    }

    fn focus_unchanged(expected: FocusSnapshot) -> bool {
        capture_focus_snapshot() == Some(expected)
    }

    fn window_process_id(hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: `GetWindowThreadProcessId` writes the owner process ID into
        // `pid` when given a valid mutable pointer.
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        pid
    }

    fn window_class_name(hwnd: HWND) -> Option<String> {
        let mut buffer = [0u16; 256];
        // SAFETY: `GetClassNameW` writes at most `buffer.len()` UTF-16 units
        // (including NUL) and returns the number of characters copied.
        let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
        if length <= 0 {
            return None;
        }
        let length = (length as usize).min(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..length]))
    }

    fn try_uia_capture(expected_focus: FocusSnapshot, deadline: Instant) -> UiaOutcome {
        // SAFETY: This worker owns the COM initialization and all UI Automation
        // interfaces. No keyboard input or clipboard writes are performed.
        unsafe {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return UiaOutcome::Abort;
            }
            if CoInitializeEx(None, COINIT_MULTITHREADED).ok().is_err() {
                return UiaOutcome::Fallback;
            }
            let _session = ComSession;
            let Ok(automation) =
                CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            else {
                return UiaOutcome::Fallback;
            };
            let timeout_ms = uia_timeout_budget(remaining)
                .as_millis()
                .clamp(1, u32::MAX.into()) as u32;
            if automation.SetConnectionTimeout(timeout_ms).is_err()
                || automation.SetTransactionTimeout(timeout_ms).is_err()
            {
                return UiaOutcome::Fallback;
            }

            let Ok(focused) = automation.GetFocusedElement() else {
                return UiaOutcome::Fallback;
            };
            if !focus_unchanged(expected_focus) {
                return UiaOutcome::Abort;
            }
            // Fail closed if the focused element is a password control or its
            // password flag cannot be verified (e.g. stale/restricted element).
            match focused.CurrentIsPassword() {
                Ok(is_password) if !is_password.as_bool() => {}
                _ => return UiaOutcome::Abort,
            }

            let Ok(pattern) =
                focused.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            else {
                return UiaOutcome::Fallback;
            };
            let Ok(selected) = pattern.GetSelection() else {
                return UiaOutcome::Fallback;
            };
            let Ok(range_count) = selected.Length() else {
                return UiaOutcome::Fallback;
            };
            if range_count == 0 {
                return UiaOutcome::Fallback;
            }
            if !(1..=64).contains(&range_count) {
                return UiaOutcome::Abort;
            }

            let mut text = String::new();
            let mut remaining_units = MAX_SELECTION + 1;
            for i in 0..range_count {
                if Instant::now() >= deadline {
                    return UiaOutcome::Abort;
                }
                let Ok(range) = selected.GetElement(i) else {
                    return UiaOutcome::Fallback;
                };
                let Ok(piece) = range.GetText(remaining_units) else {
                    return UiaOutcome::Fallback;
                };
                if !piece.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                        remaining_units -= 1;
                    }
                    let Ok(piece_len) = i32::try_from(piece.len()) else {
                        return UiaOutcome::Abort;
                    };
                    remaining_units -= piece_len;
                    if remaining_units <= 0 {
                        return UiaOutcome::Abort;
                    }
                    text.push_str(&piece.to_string());
                }
            }
            if text.trim().is_empty() {
                return UiaOutcome::Fallback;
            }
            if !focus_unchanged(expected_focus) {
                return UiaOutcome::Abort;
            }
            let Ok(current) = automation.GetFocusedElement() else {
                return UiaOutcome::Abort;
            };
            match automation.CompareElements(&focused, &current) {
                Ok(same) if same.as_bool() => UiaOutcome::Captured(text),
                _ => UiaOutcome::Abort,
            }
        }
    }

    fn key_is_down(key: u16) -> bool {
        // SAFETY: `GetAsyncKeyState` only reads the current keyboard state; it
        // takes a virtual-key code and returns the key state as an `i16`.
        let state = unsafe { GetAsyncKeyState(i32::from(key)) };
        (state as u16 & 0x8000) != 0
    }

    fn send_key(key: VIRTUAL_KEY, release: bool) -> bool {
        let flags = if release {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS(0)
        };
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: the array contains one fully initialised `INPUT` and the size
        // passed is exactly `size_of::<INPUT>()`, as the Win32 API requires.
        let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            log::debug!("SendInput did not deliver a synthetic key event");
            return false;
        }
        true
    }

    /// Synthesise `Ctrl+C` with brief pacing so Chromium/Electron and remote
    /// sessions observe the modifier state while processing the keystroke.
    ///
    /// Returns `false` if Windows blocked the synthetic input (for example due
    /// to UIPI when the foreground window is elevated).
    fn send_ctrl_c() -> bool {
        if !send_key(VK_CONTROL, false) {
            return false;
        }
        let ctrl_guard = KeyReleaseGuard::arm(VK_CONTROL);
        sleep(Duration::from_millis(10));

        if !send_key(VK_C, false) {
            return false;
        }
        let c_guard = KeyReleaseGuard::arm(VK_C);
        sleep(Duration::from_millis(10));

        let c_released = c_guard.release_now();
        sleep(Duration::from_millis(10));
        let ctrl_released = ctrl_guard.release_now();
        c_released && ctrl_released
    }

    /// Read `CF_UNICODETEXT` while the clipboard is open.
    ///
    /// # Safety
    ///
    /// The caller must have opened the clipboard with `OpenClipboard`.
    unsafe fn read_locked_clipboard() -> ClipboardRead {
        // SAFETY: the clipboard is open, so the returned handle is owned by the
        // system and stays valid until `CloseClipboard`.
        let Ok(handle) = (unsafe { GetClipboardData(CF_UNICODETEXT) }) else {
            return ClipboardRead::Unavailable;
        };
        if handle.is_invalid() {
            return ClipboardRead::Unavailable;
        }
        let memory = HGLOBAL(handle.0);
        // SAFETY: `memory` is the clipboard's global memory block for the
        // requested format; `GlobalLock` pins it and returns a pointer to it.
        let pointer = unsafe { GlobalLock(memory) };
        if pointer.is_null() {
            return ClipboardRead::Unavailable;
        }
        let _lock = GlobalLockGuard(memory);
        // SAFETY: `memory` is a live global memory block, so `GlobalSize` only
        // reports how many bytes the clipboard owner actually allocated.
        let Some(capacity) = clipboard_capacity(unsafe { GlobalSize(memory) }) else {
            return ClipboardRead::Unavailable;
        };
        let wide = pointer as *const u16;
        // SAFETY: `GlobalSize` returns the size of the whole allocation, so
        // `wide` points at exactly `capacity` `u16` values inside the locked
        // block. Reading that slice is therefore in bounds; the scan stops at
        // the first NUL or `MAX_SELECTION_UNITS + 1` and is clamped to
        // `capacity`.
        let units = unsafe { std::slice::from_raw_parts(wide, capacity) };
        let Some(length) = bounded_utf16_text_length(units, MAX_SELECTION_UNITS) else {
            return ClipboardRead::TooLarge;
        };
        let text = String::from_utf16_lossy(&units[..length]);
        if text.trim().is_empty() {
            ClipboardRead::Unavailable
        } else {
            ClipboardRead::Text(text)
        }
    }

    fn read_clipboard_text() -> ClipboardRead {
        // SAFETY: `OpenClipboard(None)` associates the clipboard with the
        // current thread; `ClipboardGuard` pairs every open with `CloseClipboard`.
        if unsafe { OpenClipboard(None) }.is_err() {
            return ClipboardRead::Unavailable;
        }
        let _guard = ClipboardGuard;
        // SAFETY: the clipboard is open for this thread.
        unsafe { read_locked_clipboard() }
    }

    fn capture_via_clipboard(
        expected_focus: FocusSnapshot,
        deadline: Instant,
        keys: &[u16],
    ) -> Option<String> {
        if window_process_id(expected_focus.foreground) == std::process::id() {
            return None;
        }
        if let Some(class_name) = window_class_name(expected_focus.foreground) {
            if is_terminal_window_class(&class_name) {
                log::info!("skipping Ctrl+C fallback for terminal window class {class_name:?}");
                return None;
            }
        }

        if !wait_for_key_release(keys, KEY_RELEASE_WAIT, key_is_down) {
            log::info!("the shortcut is still held; not sending Ctrl+C");
            return None;
        }
        let deadline = deadline.max(Instant::now() + CLIPBOARD_WAIT);

        // Do not inject Ctrl+C if focus moved while waiting for the keys.
        if !focus_unchanged(expected_focus) {
            log::info!("focus changed before Ctrl+C; aborting selection capture");
            return None;
        }

        // SAFETY: reading the clipboard sequence number has no preconditions.
        let before = unsafe { GetClipboardSequenceNumber() };
        if before == 0 {
            log::info!("clipboard sequence number unavailable; skipping Ctrl+C capture");
            return None;
        }

        if !send_ctrl_c() {
            log::info!("SendInput could not deliver Ctrl+C; the foreground window may be elevated");
            return None;
        }

        let mut saw_change = false;
        while Instant::now() < deadline {
            // SAFETY: reading the clipboard sequence number has no preconditions.
            if !saw_change && unsafe { GetClipboardSequenceNumber() } != before {
                saw_change = true;
                // Let the clipboard owner finish SetClipboardData / CloseClipboard.
                sleep(Duration::from_millis(20));
            }
            if saw_change {
                if !focus_unchanged(expected_focus) {
                    log::info!("focus changed before clipboard read; aborting selection capture");
                    return None;
                }
                match read_clipboard_text() {
                    ClipboardRead::Text(text) => return Some(text),
                    ClipboardRead::TooLarge => {
                        log::info!("clipboard selection exceeded size limit; ignoring");
                        return None;
                    }
                    ClipboardRead::Unavailable => {}
                }
            }
            sleep(Duration::from_millis(10));
        }
        log::info!("no clipboard update after Ctrl+C; the selection was not captured");
        None
    }

    pub(super) fn capture(timeout: Duration, keys: &[u16]) -> Option<String> {
        if timeout.is_zero() {
            return None;
        }
        let started = Instant::now();
        if !CAPTURE_GATE.enter(started) {
            log::debug!("selection capture already in progress; skipping overlapping request");
            return None;
        }
        let _capture_guard = GateGuard(started);

        let deadline = started + timeout;
        let expected_focus = capture_focus_snapshot()?;

        match try_uia_capture(expected_focus, deadline) {
            UiaOutcome::Captured(text) => Some(text),
            UiaOutcome::Abort => None,
            UiaOutcome::Fallback => capture_via_clipboard(expected_focus, deadline, keys),
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use std::process::Command;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use arboard::Clipboard;

    fn clipboard_text() -> Option<String> {
        let mut clipboard = Clipboard::new().ok()?;
        clipboard.get_text().ok()
    }

    /// Upper bound for `osascript` itself; without Accessibility permission it
    /// can otherwise wait for a system dialog indefinitely.
    const OSASCRIPT_LIMIT: Duration = Duration::from_secs(2);

    fn send_command_c() -> bool {
        let mut command = Command::new("/usr/bin/osascript");
        command.args([
            "-e",
            r#"tell application "System Events" to keystroke "c" using command down"#,
        ]);
        let Ok(mut child) = command.spawn() else {
            log::info!("could not run osascript");
            return false;
        };
        let deadline = Instant::now() + OSASCRIPT_LIMIT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() {
                        return true;
                    }
                    log::info!(
                        "osascript could not send Cmd+C (status {status}); check Accessibility"
                    );
                    return false;
                }
                Ok(None) => {}
                Err(error) => {
                    log::info!("could not wait for osascript: {error}");
                    return false;
                }
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                log::info!("osascript did not finish in time; check Accessibility permission");
                return false;
            }
            sleep(Duration::from_millis(20));
        }
    }

    pub(super) fn capture(timeout: Duration) -> Option<String> {
        let before = clipboard_text();
        // Accessibility permission is required; without it `osascript` exits
        // with a non-zero status and the feature degrades to `None`.
        if !send_command_c() {
            return None;
        }

        let deadline = Instant::now() + timeout;
        loop {
            if let Some(text) = clipboard_text() {
                if !text.is_empty() && before.as_deref() != Some(text.as_str()) {
                    return Some(text);
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            sleep(Duration::from_millis(20));
        }
        log::info!("no clipboard update after Cmd+C; the selection was not captured");
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_matches_the_platform() {
        assert_eq!(is_supported(), cfg!(any(windows, target_os = "macos")));
    }

    #[test]
    fn capture_without_support_is_a_silent_none() {
        if is_supported() {
            return;
        }
        let shortcut = KeyCombo::selection();
        assert_eq!(capture(Duration::from_millis(5), &shortcut), None);
        // A second call must not panic or block either.
        assert_eq!(capture(Duration::ZERO, &shortcut), None);
    }

    #[test]
    fn clipboard_capacity_comes_from_the_allocation_size() {
        // `GlobalSize` is in bytes; the scan is in UTF-16 units.
        assert_eq!(clipboard_capacity(0), None);
        assert_eq!(clipboard_capacity(1), None);
        assert_eq!(clipboard_capacity(2), Some(1));
        assert_eq!(clipboard_capacity(6), Some(3));
        // A trailing odd byte is not a whole code unit.
        assert_eq!(clipboard_capacity(7), Some(3));
    }

    #[test]
    fn clipboard_text_stops_at_the_first_nul() {
        // The trailing junk after the terminator is part of the allocation but
        // is not text.
        assert_eq!(
            utf16_text_length(&[u16::from(b'a'), u16::from(b'b'), 0, u16::from(b'c')]),
            2
        );
        // A leading NUL is an empty string, not a 0-length malformed read.
        assert_eq!(utf16_text_length(&[0, u16::from(b'x')]), 0);
    }

    #[test]
    fn clipboard_text_is_clamped_to_the_allocation() {
        // No terminator: `GlobalSize` bounds the read, so the whole block is
        // consumed instead of scanning past it forever.
        assert_eq!(utf16_text_length(&[0x41; 4]), 4);
        assert_eq!(utf16_text_length(&[]), 0);
    }

    #[test]
    fn bounded_clipboard_text_enforces_selection_limit() {
        assert_eq!(bounded_utf16_text_length(&[0x41, 0x42, 0], 2), Some(2));
        assert_eq!(bounded_utf16_text_length(&[0x41, 0x42, 0x43, 0], 2), None);
        // Trailing bytes after NUL do not count toward the limit.
        assert_eq!(
            bounded_utf16_text_length(&[0x41, 0, 0x42, 0x43], 1),
            Some(1)
        );
        // Missing NUL with length over the limit is rejected without scanning past it.
        assert_eq!(bounded_utf16_text_length(&[0x41; 5], 4), None);
    }

    #[test]
    fn terminal_window_classes_skip_ctrl_c_fallback() {
        assert!(is_terminal_window_class("ConsoleWindowClass"));
        assert!(is_terminal_window_class("cascadia_hosting_window_class"));
        assert!(is_terminal_window_class("mintty"));
        assert!(is_terminal_window_class("PuTTY"));
        assert!(!is_terminal_window_class("Chrome_WidgetWin_1"));
        assert!(!is_terminal_window_class("MozillaWindowClass"));
        assert!(!is_terminal_window_class("Notepad"));
    }

    #[test]
    fn timeout_budgets_stay_bounded() {
        assert_eq!(
            uia_timeout_budget(Duration::from_millis(900)),
            UIA_TIMEOUT_CAP
        );
        assert_eq!(
            uia_timeout_budget(Duration::from_millis(100)),
            Duration::from_millis(100)
        );
    }

    /// A held letter keeps repeating into the document, so it must block the
    /// synthetic `Ctrl+C` just like the modifiers do.
    #[test]
    fn a_held_shortcut_letter_blocks_the_copy() {
        const VK_LETTER_D: u16 = 0x44;
        let keys = keys_to_release(&KeyCombo::selection());
        let short = Duration::from_millis(30);
        assert!(!wait_for_key_release(&keys, short, |key| key == VK_LETTER_D));
        assert!(!wait_for_key_release(&keys, short, |key| key == 0x11));
        assert!(wait_for_key_release(&keys, short, |_| false));

        let released_at = Instant::now() + Duration::from_millis(40);
        assert!(
            wait_for_key_release(&keys, Duration::from_secs(5), |key| {
                key == VK_LETTER_D && Instant::now() < released_at
            }),
            "the copy goes ahead as soon as the key is up"
        );
    }

    /// A gamepad button, a media key or a code no keyboard has.
    #[test]
    fn a_stuck_foreign_key_does_not_disable_the_capture() {
        let keys = keys_to_release(&KeyCombo::selection());
        let own: Vec<u16> = MODIFIER_KEYS.into_iter().chain([0x44]).collect();
        assert!(wait_for_key_release(&keys, Duration::ZERO, |key| {
            !own.contains(&key)
        }));
    }
}
