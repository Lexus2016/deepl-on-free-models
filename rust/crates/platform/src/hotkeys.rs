//! System-wide hotkeys.
//!
//! Registration is delegated to [`global_hotkey`], which uses `RegisterHotKey`
//! on Windows and Carbon on macOS.  The manager owns a background thread that
//! turns hotkey events into action names and a channel that [`HotkeyManager::poll`]
//! drains, so callers never block on the platform event loop.
//!
//! Linux has no supported backend here: [`HotkeyManager::is_supported`] is
//! `false`, registration returns an error and polling returns nothing.
//!
//! **Threading note:** `global_hotkey` requires the manager to be created on a
//! thread with an event loop (the main/UI thread on macOS, any message-pumping
//! thread on Windows).  Create the manager there; the internal background
//! thread only reads the global event channel.  On Windows the owning thread
//! must call [`pump_messages`] before every [`HotkeyManager::poll`], because
//! `RegisterHotKey` posts `WM_HOTKEY` to a window owned by that thread and a
//! sleeping thread never dispatches it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Once};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use ofm_config::KeyCombo;

/// `MOD_ALT` as defined by Win32.
pub const MOD_ALT: u32 = 0x0001;
/// `MOD_CONTROL` as defined by Win32.
pub const MOD_CONTROL: u32 = 0x0002;
/// `MOD_SHIFT` as defined by Win32.
pub const MOD_SHIFT: u32 = 0x0004;
/// `MOD_WIN` as defined by Win32.
pub const MOD_WIN: u32 = 0x0008;
/// `MOD_NOREPEAT` as defined by Win32.
pub const MOD_NOREPEAT: u32 = 0x4000;
/// `WM_HOTKEY` as defined by Win32.
pub const WM_HOTKEY: u32 = 0x0312;

/// Message key used when the platform has no hotkey backend.
pub const MESSAGE_UNSUPPORTED: &str = "Global shortcuts are only available on Windows and macOS.";
/// Message key used when a combo lacks Ctrl/Alt or has an unknown key.
pub const MESSAGE_INVALID: &str = "This shortcut needs Ctrl or Alt.";
/// Message key used when the key itself cannot be registered.
pub const MESSAGE_UNSUPPORTED_KEY: &str = "This key cannot be used in a global shortcut.";
/// Message key used when both actions ask for the same combination.
pub const MESSAGE_DUPLICATE: &str = "This shortcut is already used for the other action.";
/// Message key used when the operating system refuses a registration.
pub const MESSAGE_COULD_NOT_REGISTER: &str = "Could not register %@. The shortcut may be taken.";

static UNSUPPORTED_LOGGED: Once = Once::new();

/// A registration problem with a localisable, user-facing message key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyError {
    /// English message template; `%@` is replaced by the combo display.
    pub message_key: &'static str,
}

impl HotkeyError {
    /// Create an error for `message_key`.
    pub const fn new(message_key: &'static str) -> Self {
        Self { message_key }
    }

    /// Localised message with the placeholder replaced by "this shortcut".
    pub fn message(&self) -> String {
        ofm_i18n::t(self.message_key).replace("%@", "this shortcut")
    }

    /// Localised message with the placeholder replaced by `combo_display`.
    pub fn message_with(&self, combo_display: &str) -> String {
        ofm_i18n::t(self.message_key).replace("%@", combo_display)
    }
}

impl std::fmt::Display for HotkeyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl std::error::Error for HotkeyError {}

// --------------------------------------------------------------------------- //
// Combo translation (platform independent, unit-tested on Linux)
// --------------------------------------------------------------------------- //

#[allow(dead_code)] // reference Win32 translation, exercised by the tests
fn named_virtual_key(key: &str) -> Option<u32> {
    let value = match key {
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "escape" | "esc" => 0x1B,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" | "prior" => 0x21,
        "pagedown" | "pgdn" | "next" => 0x22,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "printscreen" | "print" => 0x2C,
        "menu" => 0x5D,
        "pause" => 0x13,
        "capslock" => 0x14,
        "numlock" => 0x90,
        "scrolllock" => 0x91,
        "plus" => 0xBB,
        "minus" => 0xBD,
        "comma" => 0xBC,
        "period" => 0xBE,
        "slash" => 0xBF,
        "backslash" => 0xDC,
        "semicolon" => 0xBA,
        "quote" => 0xDE,
        "grave" => 0xC0,
        "bracketleft" => 0xDB,
        "bracketright" => 0xDD,
        _ => return None,
    };
    Some(value)
}

/// US-layout virtual-key codes for unshifted punctuation.
#[allow(dead_code)] // reference Win32 translation, exercised by the tests
fn punctuation_virtual_key(character: char) -> Option<u32> {
    let value = match character {
        ';' => 0xBA,
        '=' => 0xBB,
        ',' => 0xBC,
        '-' => 0xBD,
        '.' => 0xBE,
        '/' => 0xBF,
        '`' => 0xC0,
        '[' => 0xDB,
        '\\' => 0xDC,
        ']' => 0xDD,
        '\'' => 0xDE,
        _ => return None,
    };
    Some(value)
}

/// Characters that need Shift on a US layout: character -> virtual-key code.
#[allow(dead_code)] // reference Win32 translation, exercised by the tests
fn shifted_virtual_key(character: char) -> Option<u32> {
    let value = match character {
        '!' => 0x31,
        '@' => 0x32,
        '#' => 0x33,
        '$' => 0x34,
        '%' => 0x35,
        '^' => 0x36,
        '&' => 0x37,
        '*' => 0x38,
        '(' => 0x39,
        ')' => 0x30,
        ':' => 0xBA,
        '+' => 0xBB,
        '<' => 0xBC,
        '_' => 0xBD,
        '>' => 0xBE,
        '?' => 0xBF,
        '~' => 0xC0,
        '{' => 0xDB,
        '|' => 0xDC,
        '}' => 0xDD,
        '"' => 0xDE,
        _ => return None,
    };
    Some(value)
}

/// Return `(virtual_key, needs_shift)` for a [`KeyCombo::key`] value.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn virtual_key(key: &str) -> (u32, bool) {
    let value = key.trim();
    if value.is_empty() {
        return (0, false);
    }
    let mut characters = value.chars();
    let Some(character) = characters.next() else {
        return (0, false);
    };
    if characters.next().is_none() {
        if character.is_ascii_alphabetic() {
            return (u32::from(character.to_ascii_uppercase()), false);
        }
        if character.is_ascii_digit() {
            return (u32::from(character), false);
        }
        if let Some(code) = punctuation_virtual_key(character) {
            return (code, false);
        }
        if let Some(code) = shifted_virtual_key(character) {
            return (code, true);
        }
        return (0, false);
    }
    let lowered = value.to_ascii_lowercase();
    if let Some(code) = named_virtual_key(&lowered) {
        return (code, false);
    }
    if let Some(number) = lowered
        .strip_prefix('f')
        .and_then(|digits| digits.parse::<u32>().ok())
        .filter(|number| (1..=24).contains(number))
    {
        return (0x70 + number - 1, false);
    }
    (0, false)
}

/// Translate a [`KeyCombo`] into `(MOD_* flags, virtual-key code)`.
#[allow(dead_code)] // reference Win32 translation, exercised by the tests
fn modifiers_and_vk(combo: &KeyCombo) -> (u32, u32) {
    let mut modifiers = 0;
    if combo.ctrl {
        modifiers |= MOD_CONTROL;
    }
    if combo.alt {
        modifiers |= MOD_ALT;
    }
    if combo.shift {
        modifiers |= MOD_SHIFT;
    }
    if combo.meta {
        modifiers |= MOD_WIN;
    }
    let (code, needs_shift) = virtual_key(&combo.key);
    if needs_shift {
        modifiers |= MOD_SHIFT;
    }
    (modifiers, code)
}

fn modifiers_for(combo: &KeyCombo) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    if combo.ctrl {
        modifiers |= Modifiers::CONTROL;
    }
    if combo.alt {
        modifiers |= Modifiers::ALT;
    }
    if combo.shift {
        modifiers |= Modifiers::SHIFT;
    }
    if combo.meta {
        modifiers |= Modifiers::META;
    }
    modifiers
}

/// Translate a [`KeyCombo::key`] value into a `global_hotkey` code.
fn code_for(key: &str) -> Option<(Code, bool)> {
    let (name, shift) = ofm_config::key_code(key)?;
    name.parse().ok().map(|code| (code, shift))
}

/// The combination the operating system is asked for, or why there is none.
fn hotkey_for(combo: &KeyCombo) -> Result<HotKey, HotkeyError> {
    if !combo.has_ctrl_or_alt() {
        return Err(HotkeyError::new(MESSAGE_INVALID));
    }
    let Some((code, implied_shift)) = code_for(&combo.key) else {
        log::warn!("unsupported hotkey key: {:?}", combo.key);
        return Err(HotkeyError::new(MESSAGE_UNSUPPORTED_KEY));
    };
    let mut modifiers = modifiers_for(combo);
    if implied_shift {
        modifiers |= Modifiers::SHIFT;
    }
    Ok(HotKey::new(Some(modifiers), code))
}

// --------------------------------------------------------------------------- //
// Windows message pump
// --------------------------------------------------------------------------- //

/// Pump pending Win32 messages for the calling thread.
///
/// `global_hotkey` registers shortcuts with `RegisterHotKey`, so Windows posts
/// `WM_HOTKEY` to the hidden window that the crate creates in
/// [`HotkeyManager::new`].  A window only receives messages while the thread
/// that created it runs a message loop; `HotkeyManager::poll` merely drains a
/// channel filled by that window's procedure.  The owning thread must
/// therefore pump before each poll, otherwise registration succeeds but no
/// shortcut ever fires.
///
/// The pump is non-blocking: it removes and dispatches every message already
/// queued and returns.  On platforms without Win32 this is a no-op.
#[cfg(windows)]
pub fn pump_messages() {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    let mut message = MSG::default();
    // SAFETY: `message` is a valid destination for `PeekMessageW`; `None`
    // selects every window owned by this thread and the zero filters accept
    // every message.  `PM_REMOVE` removes each message before dispatch, so the
    // loop always makes progress.
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        // SAFETY: `PeekMessageW` initialised `message`; translating and
        // dispatching it is the same work a classic `GetMessageW` loop does.
        unsafe {
            let _ = TranslateMessage(&message);
            let _ = DispatchMessageW(&message);
        }
    }
}

/// Pump pending Win32 messages for the calling thread.
///
/// This is a no-op on platforms that do not use a Win32 message loop.
#[cfg(not(windows))]
pub fn pump_messages() {}

// --------------------------------------------------------------------------- //
// Manager
// --------------------------------------------------------------------------- //

/// Registers system-wide shortcuts and hands presses back as action names.
pub struct HotkeyManager {
    manager: Option<GlobalHotKeyManager>,
    registered: HashMap<String, HotKey>,
    actions: Arc<Mutex<HashMap<u32, String>>>,
    pressed: Receiver<String>,
    _pressed_tx: Sender<String>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl HotkeyManager {
    /// Create a manager and start its background event thread.
    ///
    /// Create it on the thread that owns the platform event loop.
    pub fn new() -> Self {
        let (pressed_tx, pressed) = mpsc::channel();
        let actions = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let mut manager = None;
        let mut worker = None;
        if Self::is_supported() {
            match GlobalHotKeyManager::new() {
                Ok(created) => {
                    manager = Some(created);
                    let actions = Arc::clone(&actions);
                    let stop = Arc::clone(&stop);
                    let sender = pressed_tx.clone();
                    match thread::Builder::new()
                        .name("ofm-hotkeys-events".to_string())
                        .spawn(move || poll_events(sender, actions, stop))
                    {
                        Ok(handle) => worker = Some(handle),
                        Err(error) => {
                            log::warn!("could not start the hotkey event thread: {error}");
                        }
                    }
                }
                Err(error) => {
                    log::warn!("could not initialise the global hotkey manager: {error}");
                }
            }
        }
        Self {
            manager,
            registered: HashMap::new(),
            actions,
            pressed,
            _pressed_tx: pressed_tx,
            stop,
            worker,
        }
    }

    /// Whether this platform has a hotkey backend.
    pub const fn is_supported() -> bool {
        cfg!(any(windows, target_os = "macos"))
    }

    /// Register `action` for `combo`, replacing an existing binding.
    pub fn register(&mut self, action: &str, combo: &KeyCombo) -> Result<(), HotkeyError> {
        let name = action.trim();
        if name.is_empty() {
            return Err(HotkeyError::new(MESSAGE_INVALID));
        }
        if !Self::is_supported() {
            UNSUPPORTED_LOGGED.call_once(|| {
                log::info!("global shortcuts are not supported on this platform");
            });
            return Err(HotkeyError::new(MESSAGE_UNSUPPORTED));
        }
        let hotkey = hotkey_for(combo)?;

        if self.registered.get(name) == Some(&hotkey) {
            return Ok(());
        }
        let Some(manager) = self.manager.as_ref() else {
            return Err(HotkeyError::new(MESSAGE_COULD_NOT_REGISTER));
        };
        if let Err(error) = manager.register(hotkey) {
            log::warn!(
                "could not register {} ({}): {error}",
                combo.display(),
                hotkey.key
            );
            return Err(HotkeyError::new(MESSAGE_COULD_NOT_REGISTER));
        }
        self.remove_registration(name);
        if let Ok(mut actions) = self.actions.lock() {
            actions.insert(hotkey.id(), name.to_string());
        }
        self.registered.insert(name.to_string(), hotkey);
        Ok(())
    }

    /// Remove every registered shortcut.
    pub fn unregister_all(&mut self) {
        let hotkeys: Vec<HotKey> = self.registered.drain().map(|(_, hotkey)| hotkey).collect();
        if let Some(manager) = self.manager.as_ref() {
            for hotkey in hotkeys {
                if let Err(error) = manager.unregister(hotkey) {
                    log::debug!("could not unregister a hotkey: {error}");
                }
            }
        }
        if let Ok(mut actions) = self.actions.lock() {
            actions.clear();
        }
    }

    /// Actions pressed since the previous call.
    ///
    /// Call this on the thread that created the manager, after
    /// [`pump_messages`], so Windows can dispatch pending `WM_HOTKEY` events.
    pub fn poll(&mut self) -> Vec<String> {
        let mut pressed = Vec::new();
        while let Ok(action) = self.pressed.try_recv() {
            pressed.push(action);
        }
        pressed
    }

    /// Release the shortcut of `action`, if it has one.
    pub fn unregister(&mut self, action: &str) {
        self.remove_registration(action.trim());
    }

    fn remove_registration(&mut self, action: &str) {
        if let Some(hotkey) = self.registered.remove(action) {
            if let Some(manager) = self.manager.as_ref() {
                if let Err(error) = manager.unregister(hotkey) {
                    log::debug!("could not unregister {action}: {error}");
                }
            }
            if let Ok(mut actions) = self.actions.lock() {
                actions.remove(&hotkey.id());
            }
        }
    }
}

impl Default for HotkeyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        self.unregister_all();
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

// --------------------------------------------------------------------------- //
// Dispatch loop
// --------------------------------------------------------------------------- //

/// How often the owning thread pumps messages and polls for presses.
const POLL_INTERVAL: Duration = Duration::from_millis(60);

/// Whether a failed registration is due for another attempt.
///
/// Kept pure so a test can move the clock instead of sleeping for half a minute.
fn retry_due(failed_at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(failed_at) >= REGISTRATION_RETRY
}

/// How long to wait before retrying a registration that failed.
///
/// A shortcut is refused while another process holds it - two copies of the
/// application, or a tool that owns the same combination - and that conflict
/// usually disappears. Retrying only on the next settings event left the
/// shortcuts dead for the rest of the session.
const REGISTRATION_RETRY: Duration = Duration::from_secs(30);

/// Ticks between heartbeat lines (five minutes at [`POLL_INTERVAL`]).
///
/// A log that stops beating proves the loop is blocked; a log that keeps
/// beating while a press has no "finished" line proves the capture is blocked.
const HEARTBEAT_TICKS: u64 = 5_000;

/// The manager operations the dispatch loop needs.
///
/// [`HotkeyManager`] is the real implementation; tests use a fake so a
/// panicking or blocking action can be delivered without a window or an event
/// loop.
pub trait HotkeyBackend {
    /// Register `action` for `combo`, preserving its existing binding on failure.
    fn register(&mut self, action: &str, combo: &KeyCombo) -> Result<(), HotkeyError>;
    /// Release the binding of `action`, if there is one.
    fn unregister(&mut self, action: &str);
    /// Actions pressed since the previous call.
    fn poll(&mut self) -> Vec<String>;
}

impl HotkeyBackend for HotkeyManager {
    fn register(&mut self, action: &str, combo: &KeyCombo) -> Result<(), HotkeyError> {
        HotkeyManager::register(self, action, combo)
    }

    fn unregister(&mut self, action: &str) {
        HotkeyManager::unregister(self, action);
    }

    fn poll(&mut self) -> Vec<String> {
        HotkeyManager::poll(self)
    }
}

/// Why [`run_hotkey_loop`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopExit {
    /// The caller's stop flag was set (tests only; the shell never sets it).
    Stopped,
}

/// A pair of shortcuts to install.
#[derive(Debug)]
pub struct HotkeyChange {
    /// Shortcut that translates the clipboard.
    pub clipboard: KeyCombo,
    /// Shortcut that translates the selection.
    pub selection: KeyCombo,
    /// Set when the user is waiting for the answer: the pair is then installed
    /// completely or not at all, and the previous shortcuts keep working.
    pub reply: Option<Sender<Result<(), String>>>,
}

impl From<(KeyCombo, KeyCombo)> for HotkeyChange {
    fn from((clipboard, selection): (KeyCombo, KeyCombo)) -> Self {
        Self {
            clipboard,
            selection,
            reply: None,
        }
    }
}

/// Longest time one capture may keep the others out.
///
/// Reading the clipboard can block for as long as the program that owns it does
/// not answer. After this time the capture is given up, so one frozen program
/// cannot disable the shortcuts until the application is restarted.
pub(crate) const CAPTURE_LIMIT: Duration = Duration::from_secs(8);

/// Longest time the shortcuts stay released while the user records a new one.
///
/// The dialog ends the recording itself; this covers one that never does.
const RECORDING_LIMIT: Duration = Duration::from_secs(60);

/// What the shell asks the hotkey thread for.
#[derive(Debug)]
pub enum HotkeyRequest {
    /// Install a pair of shortcuts.
    Install(HotkeyChange),
    /// Release the shortcuts while the user records a new combination, or take
    /// them back. Windows never delivers a registered combination to a window,
    /// so the recorder could not see the current ones.
    Record {
        /// Whether a recording starts or ends.
        active: bool,
        /// Answered when it is done.
        reply: Option<Sender<()>>,
    },
}

impl From<(KeyCombo, KeyCombo)> for HotkeyRequest {
    fn from(pair: (KeyCombo, KeyCombo)) -> Self {
        Self::Install(pair.into())
    }
}

/// Lets one capture run at a time and forgets one that never ends.
#[derive(Default)]
pub(crate) struct CaptureGate {
    running: Mutex<Option<Instant>>,
}

impl CaptureGate {
    pub(crate) const fn new() -> Self {
        Self {
            running: Mutex::new(None),
        }
    }

    /// Register a capture started at `now`, unless another one is running.
    pub(crate) fn enter(&self, now: Instant) -> bool {
        let mut running = self.lock();
        if let Some(started) = *running {
            if now.saturating_duration_since(started) < CAPTURE_LIMIT {
                return false;
            }
            log::error!("giving up on a capture that did not finish in {CAPTURE_LIMIT:?}");
        }
        *running = Some(now);
        true
    }

    /// End the capture started at `started`; a newer one keeps the gate.
    pub(crate) fn leave(&self, started: Instant) {
        let mut running = self.lock();
        if *running == Some(started) {
            *running = None;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.running
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// Opens the gate again even when the worker unwinds.
struct CaptureGuard {
    gate: Arc<CaptureGate>,
    started: Instant,
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        self.gate.leave(self.started);
    }
}

/// The polling and dispatch body of the hotkey thread.
///
/// This is separate from [`run_hotkey_loop`] so tests can drive it
/// deterministically with a fake [`HotkeyBackend`].  The body never performs a
/// capture itself: every action is handed to a worker thread, so a slow or
/// panicking capture cannot stop registration or later presses.
pub struct HotkeyLoop<B, D, R> {
    backend: B,
    dispatch: Arc<D>,
    report: R,
    /// The combination each action holds right now.
    held: HashMap<&'static str, KeyCombo>,
    applied: Option<(KeyCombo, KeyCombo)>,
    /// The pair whose registration failed, and when, so it can be retried.
    last_attempt: Option<((KeyCombo, KeyCombo), Instant)>,
    /// Since when the shortcuts are released for a recording.
    recording: Option<Instant>,
    capture: Arc<CaptureGate>,
}

impl<B, D, R> HotkeyLoop<B, D, R>
where
    B: HotkeyBackend,
    D: Fn(&str) + Send + Sync + 'static,
    R: FnMut(&str, &KeyCombo, Result<(), HotkeyError>),
{
    /// Wrap a backend and the two callbacks the loop drives.
    ///
    /// `dispatch` runs on a worker thread for each accepted press; `report`
    /// receives the outcome of every registration attempt.
    pub fn new(backend: B, dispatch: D, report: R) -> Self {
        Self {
            backend,
            dispatch: Arc::new(dispatch),
            report,
            held: HashMap::new(),
            applied: None,
            last_attempt: None,
            recording: None,
            capture: Arc::new(CaptureGate::new()),
        }
    }

    /// Apply queued settings changes and start workers for pressed actions.
    ///
    /// Returns `false` when the settings channel is closed; the loop keeps
    /// polling presses in that case, it only loses the ability to re-register.
    pub fn tick(&mut self, changes: &Receiver<HotkeyRequest>) -> bool {
        let mut connected = true;
        loop {
            match changes.try_recv() {
                Ok(request) => self.answer(request, Instant::now()),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    connected = false;
                    break;
                }
            }
        }
        self.keep_registered(Instant::now());
        for action in self.backend.poll() {
            self.start(action);
        }
        connected
    }

    fn answer(&mut self, request: HotkeyRequest, now: Instant) {
        match request {
            HotkeyRequest::Install(change) => {
                let pair = (change.clipboard, change.selection);
                // A settings event about something else does not end a recording.
                if self.recording.is_some() && self.stored() != Some(&pair) {
                    self.end_recording();
                }
                match change.reply {
                    Some(reply) => {
                        self.end_recording();
                        let _ = reply.send(self.replace(&pair.0, &pair.1));
                    }
                    None if self.recording.is_none() => self.apply(&pair.0, &pair.1),
                    None => {}
                }
            }
            HotkeyRequest::Record { active, reply } => {
                if active {
                    log::info!("releasing the shortcuts while a new one is recorded");
                    self.release("clipboard");
                    self.release("selection");
                    self.recording = Some(now);
                } else {
                    self.end_recording();
                }
                if let Some(reply) = reply {
                    let _ = reply.send(());
                }
            }
        }
    }

    /// The pair of the settings, whether or not all of it is registered.
    fn stored(&self) -> Option<&(KeyCombo, KeyCombo)> {
        self.applied
            .as_ref()
            .or(self.last_attempt.as_ref().map(|(pair, _)| pair))
    }

    /// Take the shortcuts back after a recording.
    fn end_recording(&mut self) {
        if self.recording.take().is_none() {
            return;
        }
        if let Some((clipboard, selection)) = self.stored().cloned() {
            self.applied = None;
            self.apply(&clipboard, &selection);
        }
    }

    /// End a forgotten recording and retry what could not be registered.
    fn keep_registered(&mut self, now: Instant) {
        if let Some(since) = self.recording {
            if now.saturating_duration_since(since) < RECORDING_LIMIT {
                return;
            }
            log::warn!("the recording of a shortcut was not finished; restoring the shortcuts");
            self.end_recording();
        }
        // Retry a pair that could not be registered, roughly twice a minute.
        if let Some((pair, failed_at)) = &self.last_attempt {
            if retry_due(*failed_at, now) {
                let (clipboard, selection) = pair.clone();
                log::info!(
                    "retrying the hotkey registration: {} and {}",
                    clipboard.display(),
                    selection.display()
                );
                self.applied = None;
                self.apply(&clipboard, &selection);
            }
        }
    }

    /// Register as much of a stored pair as possible.
    fn apply(&mut self, clipboard: &KeyCombo, selection: &KeyCombo) {
        let pair = (clipboard.clone(), selection.clone());
        if self.applied.as_ref() == Some(&pair) {
            // Every settings change emits the whole snapshot; re-registering an
            // unchanged pair opens a window in which another process can take
            // the combination, after which registration fails permanently.
            log::debug!("hotkey combinations unchanged; keeping the existing registration");
            return;
        }

        // Never trade a working registration for an empty one. A settings event
        // carrying no combination would otherwise unregister both shortcuts and
        // leave the application without any until it is restarted.
        if clipboard.key.is_empty() || selection.key.is_empty() {
            log::warn!("empty hotkey combination; keeping the existing registration");
            return;
        }

        let results = self.register_pair(clipboard, selection);
        let registered = results.iter().all(|(_, _, result)| result.is_ok());
        for (action, combo, result) in results {
            match &result {
                Ok(()) => log::info!("registered the {action} shortcut: {}", combo.display()),
                Err(error) => log::warn!(
                    "could not register the {action} shortcut {}: {error}",
                    combo.display()
                ),
            }
            (self.report)(action, &combo, result);
        }
        // A failed attempt leaves `applied` empty, so the same pair is retried
        // on the next settings event - but that event may never come, and the
        // other process holding the combination may well have exited by then.
        // `tick` therefore retries this pair on a timer as well.
        if registered {
            self.applied = Some(pair);
            self.last_attempt = None;
        } else {
            self.applied = None;
            self.last_attempt = Some((pair, Instant::now()));
        }
    }

    /// Install a pair the user has just chosen, or change nothing at all.
    ///
    /// Only a shortcut that was changed can be refused. One that stays and that
    /// another program holds does not work either way, and it is retried.
    fn replace(&mut self, clipboard: &KeyCombo, selection: &KeyCombo) -> Result<(), String> {
        let before = self.held.clone();
        let changed = |action: &str, combo: &KeyCombo| {
            self.stored().is_none_or(|(clipboard, selection)| {
                combo
                    != if action == "clipboard" {
                        clipboard
                    } else {
                        selection
                    }
            })
        };
        let changes = [
            changed("clipboard", clipboard),
            changed("selection", selection),
        ];
        let results = self.register_pair(clipboard, selection);
        let failure = results
            .iter()
            .zip(changes)
            .find_map(|((_, combo, result), changed)| {
                let error = result.as_ref().err()?;
                (changed || error.message_key == MESSAGE_DUPLICATE)
                    .then(|| error.message_with(&combo.display()))
            });
        if let Some(message) = failure {
            log::warn!("keeping the previous shortcuts: {message}");
            for (action, _, _) in &results {
                if self.held.get(action) != before.get(action) {
                    self.release(action);
                }
            }
            for (action, combo) in &before {
                if let Err(error) = self.hold(action, combo) {
                    log::error!("could not restore the {action} shortcut: {error}");
                    // The timer brings it back once the combination is free.
                    self.last_attempt = self
                        .applied
                        .take()
                        .map(|pair| (pair, Instant::now()))
                        .or(self.last_attempt.take());
                }
            }
            return Err(message);
        }
        let complete = results.iter().all(|(_, _, result)| result.is_ok());
        for (action, combo, result) in results {
            (self.report)(action, &combo, result);
        }
        let pair = (clipboard.clone(), selection.clone());
        if complete {
            self.applied = Some(pair);
            self.last_attempt = None;
        } else {
            self.applied = None;
            self.last_attempt = Some((pair, Instant::now()));
        }
        Ok(())
    }

    /// Register both actions, first releasing what one takes from the other.
    ///
    /// The operating system refuses a combination this process still holds, so
    /// exchanging the two shortcuts needs both old ones released first. Other
    /// changes keep the old binding until the new one is in place.
    fn register_pair(
        &mut self,
        clipboard: &KeyCombo,
        selection: &KeyCombo,
    ) -> [(&'static str, KeyCombo, Result<(), HotkeyError>); 2] {
        for (action, taken) in [("clipboard", selection), ("selection", clipboard)] {
            let moves = |held: &KeyCombo| matches!((hotkey_for(held), hotkey_for(taken)), (Ok(held), Ok(taken)) if held == taken);
            if self.held.get(action).is_some_and(moves) {
                self.release(action);
            }
        }
        let first = self.hold("clipboard", clipboard);
        let duplicate = matches!((hotkey_for(clipboard), hotkey_for(selection)), (Ok(one), Ok(other)) if one == other);
        let second = if duplicate {
            Err(HotkeyError::new(MESSAGE_DUPLICATE))
        } else {
            self.hold("selection", selection)
        };
        [
            ("clipboard", clipboard.clone(), first),
            ("selection", selection.clone(), second),
        ]
    }

    fn hold(&mut self, action: &'static str, combo: &KeyCombo) -> Result<(), HotkeyError> {
        if self.held.get(action) == Some(combo) {
            return Ok(());
        }
        self.backend.register(action, combo)?;
        self.held.insert(action, combo.clone());
        Ok(())
    }

    fn release(&mut self, action: &'static str) {
        self.backend.unregister(action);
        self.held.remove(action);
    }

    /// Hand one action to its own worker thread.
    fn start(&mut self, action: String) {
        log::info!("global hotkey pressed: {action}");
        let started = Instant::now();
        if !self.capture.enter(started) {
            // A repeat while a capture is still running must not start a second
            // one: two captures fight over the clipboard and the source text.
            log::warn!("ignoring the {action} shortcut: the previous capture is still running");
            return;
        }
        let guard = CaptureGuard {
            gate: Arc::clone(&self.capture),
            started,
        };
        let dispatch = Arc::clone(&self.dispatch);
        let worker_action = action.clone();
        let name = format!("ofm-hotkey-{action}");
        let spawned = thread::Builder::new().name(name).spawn(move || {
            // Dropped on normal return and on unwind, releasing the gate.
            let _guard = guard;
            dispatch(&worker_action);
            log::info!("the {worker_action} shortcut finished");
        });
        if let Err(error) = spawned {
            log::error!("could not start the {action} shortcut worker: {error}");
        }
    }
}

/// Own the manager on one thread: pump Win32 messages, apply settings, poll and
/// dispatch presses until `stop` is set (tests) or the process exits.
///
/// Pass `None` from the shell: the loop then runs for the lifetime of the
/// process, and any return is an error the caller must log.
pub fn run_hotkey_loop<B, D, R>(
    backend: B,
    changes: &Receiver<HotkeyRequest>,
    dispatch: D,
    report: R,
    stop: Option<&AtomicBool>,
) -> LoopExit
where
    B: HotkeyBackend,
    D: Fn(&str) + Send + Sync + 'static,
    R: FnMut(&str, &KeyCombo, Result<(), HotkeyError>),
{
    let mut state = HotkeyLoop::new(backend, dispatch, report);
    let mut warned = false;
    let mut ticks: u64 = 0;
    loop {
        // On Windows the manager's hidden window only dispatches `WM_HOTKEY`
        // while its owning thread pumps the message queue.
        pump_messages();
        if !state.tick(changes) && !warned {
            log::error!(
                "the hotkey settings channel closed; shortcuts keep working but will not \
                 follow settings changes"
            );
            warned = true;
        }
        ticks += 1;
        if ticks % HEARTBEAT_TICKS == 0 {
            log::info!("hotkey loop alive; shortcuts are still being polled");
        }
        if stop.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return LoopExit::Stopped;
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn poll_events(
    sender: Sender<String>,
    actions: Arc<Mutex<HashMap<u32, String>>>,
    stop: Arc<AtomicBool>,
) {
    let receiver = GlobalHotKeyEvent::receiver();
    while !stop.load(Ordering::Relaxed) {
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(event) => {
                if event.state() != HotKeyState::Pressed {
                    continue;
                }
                let action = actions
                    .lock()
                    .ok()
                    .and_then(|actions| actions.get(&event.id()).cloned());
                if let Some(action) = action {
                    if sender.send(action).is_err() {
                        break;
                    }
                }
            }
            Err(_) => {
                // Nothing arrived; loop again so `stop` is observed promptly.
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(key: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> KeyCombo {
        KeyCombo {
            key: key.to_string(),
            ctrl,
            alt,
            shift,
            meta,
        }
    }

    #[test]
    fn ctrl_alt_t() {
        let (modifiers, vk) = modifiers_and_vk(&combo("t", true, true, false, false));
        assert_eq!(modifiers, MOD_CONTROL | MOD_ALT);
        assert_eq!(vk, u32::from(b'T'));
    }

    #[test]
    fn ctrl_shift_f5() {
        let (modifiers, vk) = modifiers_and_vk(&combo("f5", true, false, true, false));
        assert_eq!(modifiers, MOD_CONTROL | MOD_SHIFT);
        assert_eq!(vk, 0x74);
    }

    #[test]
    fn alt_1() {
        let (modifiers, vk) = modifiers_and_vk(&combo("1", false, true, false, false));
        assert_eq!(modifiers, MOD_ALT);
        assert_eq!(vk, 0x31);
    }

    #[test]
    fn modifier_translation_details() {
        assert_eq!(
            modifiers_and_vk(&combo("t", true, false, false, false)).0,
            MOD_CONTROL
        );
        assert_eq!(
            modifiers_and_vk(&combo("t", false, false, false, true)).0,
            MOD_WIN
        );
        assert_eq!(
            modifiers_and_vk(&combo("t", false, false, false, false)),
            (0, u32::from(b'T'))
        );
        assert_eq!(
            modifiers_and_vk(&combo("t", false, false, true, false)),
            (MOD_SHIFT, u32::from(b'T'))
        );
    }

    #[test]
    fn named_keys_and_punctuation() {
        assert_eq!(
            modifiers_and_vk(&combo("space", true, false, false, false)).1,
            0x20
        );
        assert_eq!(
            modifiers_and_vk(&combo("F12", true, false, false, false)).1,
            0x7B
        );
        assert_eq!(
            modifiers_and_vk(&combo("+", true, false, false, false)),
            (MOD_CONTROL | MOD_SHIFT, 0xBB)
        );
    }

    #[test]
    fn unknown_key_has_no_virtual_key() {
        assert_eq!(
            modifiers_and_vk(&combo("definitely-not-a-key", true, false, false, false)),
            (MOD_CONTROL, 0)
        );
        assert_eq!(
            modifiers_and_vk(&combo("", true, false, false, false)),
            (MOD_CONTROL, 0)
        );
    }

    #[test]
    fn standard_combo_matches_the_contract() {
        let (modifiers, vk) = modifiers_and_vk(&KeyCombo::standard());
        assert_eq!(modifiers, MOD_CONTROL | MOD_ALT);
        assert_eq!(vk, u32::from(b'T'));
    }

    #[test]
    fn code_translation_for_global_hotkey() {
        assert_eq!(code_for("t"), Some((Code::KeyT, false)));
        assert_eq!(code_for("T"), Some((Code::KeyT, false)));
        assert_eq!(code_for("1"), Some((Code::Digit1, false)));
        assert_eq!(code_for("f12"), Some((Code::F12, false)));
        assert_eq!(code_for("space"), Some((Code::Space, false)));
        assert_eq!(code_for("+"), Some((Code::Equal, true)));
        assert_eq!(code_for("definitely-not-a-key"), None);
        assert_eq!(code_for(""), None);
    }

    #[test]
    fn global_modifiers_translation() {
        let modifiers = modifiers_for(&combo("t", true, true, true, true));
        assert!(modifiers.contains(Modifiers::CONTROL));
        assert!(modifiers.contains(Modifiers::ALT));
        assert!(modifiers.contains(Modifiers::SHIFT));
        assert!(modifiers.contains(Modifiers::META));
        assert!(modifiers_for(&combo("t", false, false, false, false)).is_empty());
    }

    #[test]
    fn support_matches_the_platform() {
        assert_eq!(
            HotkeyManager::is_supported(),
            cfg!(any(windows, target_os = "macos"))
        );
    }

    #[test]
    fn register_without_support_returns_a_typed_error() {
        if HotkeyManager::is_supported() {
            return;
        }
        let mut manager = HotkeyManager::new();
        let error = manager
            .register("translate", &combo("t", true, true, false, false))
            .expect_err("registration must fail on this platform");
        assert_eq!(error.message_key, MESSAGE_UNSUPPORTED);
        assert!(error.message().contains("Windows"));
        assert!(manager.poll().is_empty());
    }

    #[test]
    fn invalid_combo_is_rejected_before_registration() {
        if HotkeyManager::is_supported() {
            return;
        }
        let mut manager = HotkeyManager::new();
        let error = manager
            .register("translate", &combo("t", false, false, false, false))
            .expect_err("a combo without Ctrl/Alt is invalid");
        // Unsupported platforms report the platform first; supported ones
        // report the invalid combo.
        assert!(error.message_key == MESSAGE_INVALID || error.message_key == MESSAGE_UNSUPPORTED);
    }

    #[test]
    fn unregister_without_registration_is_silent() {
        let mut manager = HotkeyManager::new();
        manager.unregister_all();
        assert!(manager.poll().is_empty());
        manager.unregister_all();
    }

    /// The shell shows these texts as they are.
    #[test]
    fn every_failure_is_translated() {
        use ofm_i18n::{t_in, AppLanguage};
        for key in [
            MESSAGE_UNSUPPORTED,
            MESSAGE_INVALID,
            MESSAGE_UNSUPPORTED_KEY,
            MESSAGE_DUPLICATE,
            MESSAGE_COULD_NOT_REGISTER,
        ] {
            for language in [AppLanguage::Uk, AppLanguage::De, AppLanguage::Pl] {
                assert_ne!(t_in(key, language), key, "{language:?}");
            }
        }
    }

    #[test]
    fn error_message_contains_the_combo_display() {
        let error = HotkeyError::new(MESSAGE_COULD_NOT_REGISTER);
        let message = error.message_with("Ctrl+Alt+T");
        assert!(message.contains("Ctrl+Alt+T"));
        assert_eq!(error.to_string(), error.message());
    }

    #[test]
    fn mod_constants_match_win32() {
        assert_eq!((MOD_ALT, MOD_CONTROL, MOD_SHIFT), (0x0001, 0x0002, 0x0004));
        assert_eq!(MOD_NOREPEAT, 0x4000);
        assert_eq!(WM_HOTKEY, 0x0312);
    }

    // ------------------------------------------------------------- loop tests

    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    /// A manager that records calls and serves queued actions, so the loop can
    /// be tested without a window, a message pump or a real shortcut.
    struct FakeBackend {
        pressed: Arc<Mutex<VecDeque<Vec<String>>>>,
        registrations: Arc<AtomicUsize>,
        /// How many upcoming registrations to refuse, to model a combination
        /// another process is holding.
        fail_next: Arc<AtomicUsize>,
        /// What the operating system holds, by action.
        bound: Arc<Mutex<HashMap<String, KeyCombo>>>,
        /// Combinations another process holds.
        taken: Vec<KeyCombo>,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self {
                pressed: Arc::new(Mutex::new(VecDeque::new())),
                registrations: Arc::new(AtomicUsize::new(0)),
                fail_next: Arc::new(AtomicUsize::new(0)),
                bound: Arc::new(Mutex::new(HashMap::new())),
                taken: Vec::new(),
            }
        }
    }

    impl HotkeyBackend for FakeBackend {
        fn register(&mut self, action: &str, combo: &KeyCombo) -> Result<(), HotkeyError> {
            self.registrations.fetch_add(1, Ordering::SeqCst);
            // Plain load-and-decrement: `fetch_update` is deprecated on newer
            // stable and `try_update` does not exist on 1.96, and this fake is
            // only ever touched from one test thread.
            if self.fail_next.load(Ordering::SeqCst) > 0 {
                self.fail_next.fetch_sub(1, Ordering::SeqCst);
                return Err(HotkeyError::new("This shortcut needs Ctrl or Alt."));
            }
            hotkey_for(combo)?;
            let mut bound = self.bound.lock().unwrap_or_else(|p| p.into_inner());
            // `RegisterHotKey` refuses a combination that is already held, also
            // by this process.
            if self.taken.contains(combo) || bound.values().any(|held| held == combo) {
                return Err(HotkeyError::new(MESSAGE_COULD_NOT_REGISTER));
            }
            bound.insert(action.to_string(), combo.clone());
            Ok(())
        }

        fn unregister(&mut self, action: &str) {
            self.bound
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(action);
        }

        fn poll(&mut self) -> Vec<String> {
            self.pressed
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .pop_front()
                .unwrap_or_default()
        }
    }

    fn default_pair() -> (KeyCombo, KeyCombo) {
        (KeyCombo::standard(), KeyCombo::selection())
    }

    /// Queue one poll's actions from the test thread.
    fn push_actions(pressed: &Arc<Mutex<VecDeque<Vec<String>>>>, actions: &[&str]) {
        let actions = actions.iter().map(|action| action.to_string()).collect();
        pressed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push_back(actions);
    }

    #[test]
    fn identical_settings_events_do_not_unregister_the_shortcuts() {
        let (updates, changes) = mpsc::channel();
        let backend = FakeBackend::new();
        let registrations = Arc::clone(&backend.registrations);
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});

        updates.send(default_pair().into()).expect("send settings");
        assert!(hotkeys.tick(&changes));
        assert_eq!(registrations.load(Ordering::SeqCst), 2);

        // Two further events with the same combinations are what every
        // settings save emits; they must not touch the registration.
        registrations.store(0, Ordering::SeqCst);
        updates.send(default_pair().into()).expect("send settings");
        updates.send(default_pair().into()).expect("send settings");
        assert!(hotkeys.tick(&changes));
        assert_eq!(
            registrations.load(Ordering::SeqCst),
            0,
            "an unchanged pair must not register again"
        );
    }

    #[test]
    fn an_empty_pair_never_replaces_a_working_registration() {
        // The failure from the field: a settings event arrived with an empty
        // shortcut, the working ones were unregistered, both registrations then
        // failed with "This shortcut needs Ctrl or Alt", and the application had
        // no shortcuts until it was restarted.
        let (updates, changes) = mpsc::channel();
        let backend = FakeBackend::new();
        let registrations = Arc::clone(&backend.registrations);
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});

        updates.send(default_pair().into()).expect("send settings");
        assert!(hotkeys.tick(&changes));
        registrations.store(0, Ordering::SeqCst);

        updates
            .send((KeyCombo::default(), KeyCombo::default()).into())
            .expect("send settings");
        assert!(hotkeys.tick(&changes));
        assert_eq!(
            registrations.load(Ordering::SeqCst),
            0,
            "an unusable pair must not be registered"
        );
        assert_eq!(
            hotkeys.applied,
            Some(default_pair()),
            "the working pair stays the applied one"
        );
    }

    #[test]
    fn a_failed_registration_is_scheduled_for_a_retry() {
        let (updates, changes) = mpsc::channel();
        let backend = FakeBackend::new();
        backend.fail_next.store(2, Ordering::SeqCst);
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});

        updates.send(default_pair().into()).expect("send settings");
        assert!(hotkeys.tick(&changes));
        assert!(
            hotkeys.applied.is_none(),
            "a pair that did not register is not remembered as applied"
        );
        let (pair, failed_at) = hotkeys
            .last_attempt
            .clone()
            .expect("the failed pair is kept for a retry");
        assert_eq!(pair, default_pair());
        assert!(!retry_due(failed_at, Instant::now()));
        assert!(retry_due(failed_at, failed_at + REGISTRATION_RETRY));
    }

    #[test]
    fn a_changed_pair_is_registered_again() {
        let (updates, changes) = mpsc::channel();
        let backend = FakeBackend::new();
        let registrations = Arc::clone(&backend.registrations);
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});

        updates.send(default_pair().into()).expect("send settings");
        assert!(hotkeys.tick(&changes));
        registrations.store(0, Ordering::SeqCst);

        let mut changed = KeyCombo::selection();
        changed.key = "f".to_string();
        updates
            .send((KeyCombo::standard(), changed).into())
            .expect("send settings");
        assert!(hotkeys.tick(&changes));
        assert_eq!(
            registrations.load(Ordering::SeqCst),
            1,
            "only the changed shortcut is registered again"
        );
    }

    fn with_key(key: &str) -> KeyCombo {
        combo(key, true, true, false, false)
    }

    /// Send a pair the user has chosen and return the answer.
    fn choose<D, R>(
        hotkeys: &mut HotkeyLoop<FakeBackend, D, R>,
        clipboard: KeyCombo,
        selection: KeyCombo,
    ) -> Result<(), String>
    where
        D: Fn(&str) + Send + Sync + 'static,
        R: FnMut(&str, &KeyCombo, Result<(), HotkeyError>),
    {
        let (updates, changes) = mpsc::channel();
        let (reply, answer) = mpsc::channel();
        updates
            .send(HotkeyRequest::Install(HotkeyChange {
                clipboard,
                selection,
                reply: Some(reply),
            }))
            .expect("send the change");
        hotkeys.tick(&changes);
        answer.recv().expect("an answer")
    }

    #[test]
    fn exchanging_the_two_shortcuts_registers_both() {
        let (updates, changes) = mpsc::channel();
        let backend = FakeBackend::new();
        let bound = Arc::clone(&backend.bound);
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});
        updates
            .send((with_key("t"), with_key("d")).into())
            .expect("send");
        hotkeys.tick(&changes);

        // From the dialog, and back through a stored settings event.
        assert_eq!(choose(&mut hotkeys, with_key("d"), with_key("t")), Ok(()));
        let held = |action: &str| bound.lock().expect("bound").get(action).cloned();
        assert_eq!(held("clipboard"), Some(with_key("d")));
        assert_eq!(held("selection"), Some(with_key("t")));
        updates
            .send((with_key("t"), with_key("d")).into())
            .expect("send");
        hotkeys.tick(&changes);
        assert_eq!(held("clipboard"), Some(with_key("t")));
        assert_eq!(held("selection"), Some(with_key("d")));
        assert!(hotkeys.last_attempt.is_none(), "nothing left to retry");
    }

    #[test]
    fn a_refused_choice_keeps_the_previous_shortcuts() {
        let (updates, changes) = mpsc::channel();
        let mut backend = FakeBackend::new();
        backend.taken.push(with_key("q"));
        let bound = Arc::clone(&backend.bound);
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});
        updates
            .send((with_key("t"), with_key("d")).into())
            .expect("send");
        hotkeys.tick(&changes);
        let before = bound.lock().expect("bound").clone();

        // The first half would succeed, the second is taken by another process,
        // cannot be mapped, or repeats the first.
        for selection in ["q", "е", "x"] {
            let error = choose(&mut hotkeys, with_key("x"), with_key(selection))
                .expect_err("the pair must be refused");
            assert!(!error.is_empty() && !error.contains("%@"), "{error}");
            assert_eq!(*bound.lock().expect("bound"), before, "{selection}");
        }
        // The half that moves must come back as well.
        assert!(choose(&mut hotkeys, with_key("d"), with_key("q")).is_err());
        assert_eq!(*bound.lock().expect("bound"), before);
        assert_eq!(hotkeys.applied, Some((with_key("t"), with_key("d"))));
    }

    #[test]
    fn a_taken_shortcut_does_not_block_changing_the_other_one() {
        let (updates, changes) = mpsc::channel();
        let mut backend = FakeBackend::new();
        backend.taken.push(with_key("t"));
        let bound = Arc::clone(&backend.bound);
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});
        updates
            .send((with_key("t"), with_key("d")).into())
            .expect("send");
        hotkeys.tick(&changes);

        assert_eq!(choose(&mut hotkeys, with_key("t"), with_key("k")), Ok(()));
        let held = bound.lock().expect("bound").clone();
        assert_eq!(held.get("selection"), Some(&with_key("k")));
        assert!(!held.contains_key("clipboard"));
        // The taken one is still wanted.
        let wanted = (with_key("t"), with_key("k"));
        assert_eq!(hotkeys.stored(), Some(&wanted));
        assert!(hotkeys.last_attempt.is_some());
        // A changed one that is taken is still refused.
        assert!(choose(&mut hotkeys, with_key("k"), with_key("t")).is_err());
        assert_eq!(hotkeys.stored(), Some(&wanted));
        assert_eq!(*bound.lock().expect("bound"), held);
    }

    #[test]
    fn a_recording_releases_the_shortcuts_and_always_ends() {
        let backend = FakeBackend::new();
        let bound = Arc::clone(&backend.bound);
        let (updates, changes) = mpsc::channel::<HotkeyRequest>();
        let mut hotkeys = HotkeyLoop::new(backend, |_| {}, |_, _, _| {});
        let stored = (with_key("t"), with_key("d"));
        updates.send(stored.clone().into()).expect("send");
        hotkeys.tick(&changes);
        let registered = bound.lock().expect("bound").clone();
        assert_eq!(registered.len(), 2);
        let held = || bound.lock().expect("bound").clone();
        let record = |active| HotkeyRequest::Record {
            active,
            reply: None,
        };
        let start = Instant::now();

        // Ended by the dialog; an unrelated settings event does not end it.
        hotkeys.answer(record(true), start);
        assert!(held().is_empty());
        hotkeys.answer(stored.clone().into(), start);
        hotkeys.keep_registered(start + Duration::from_secs(59));
        assert!(held().is_empty(), "the recorder still needs every key");
        hotkeys.answer(record(false), start);
        assert_eq!(held(), registered);

        // Forgotten.
        hotkeys.answer(record(true), start);
        hotkeys.keep_registered(start + RECORDING_LIMIT);
        assert_eq!(held(), registered);

        // Ended by saving the new pair, or by a refused one.
        hotkeys.answer(record(true), start);
        assert!(choose(&mut hotkeys, with_key("е"), with_key("d")).is_err());
        assert_eq!(held(), registered);
        hotkeys.answer(record(true), start);
        assert_eq!(choose(&mut hotkeys, with_key("d"), with_key("t")), Ok(()));
        assert_eq!(held().get("clipboard"), Some(&with_key("d")));
        assert_eq!(held().get("selection"), Some(&with_key("t")));
    }

    #[test]
    fn a_stored_pair_with_one_bad_half_still_registers_the_other() {
        let (updates, changes) = mpsc::channel();
        let backend = FakeBackend::new();
        let bound = Arc::clone(&backend.bound);
        let reports = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&reports);
        let mut hotkeys = HotkeyLoop::new(
            backend,
            |_| {},
            move |action: &str, _: &KeyCombo, result: Result<(), HotkeyError>| {
                sink.lock()
                    .expect("reports")
                    .push((action.to_string(), result.err().map(|e| e.message_key)));
            },
        );
        updates
            .send((with_key("е"), with_key("d")).into())
            .expect("send");
        hotkeys.tick(&changes);
        assert!(bound.lock().expect("bound").contains_key("selection"));
        assert_eq!(
            *reports.lock().expect("reports"),
            vec![
                ("clipboard".to_string(), Some(MESSAGE_UNSUPPORTED_KEY)),
                ("selection".to_string(), None),
            ]
        );
    }

    #[test]
    fn a_capture_that_never_ends_does_not_disable_the_shortcuts() {
        let gate = CaptureGate::new();
        let first = Instant::now();
        assert!(gate.enter(first));
        assert!(!gate.enter(first + Duration::from_secs(1)));
        let second = first + CAPTURE_LIMIT;
        assert!(gate.enter(second), "a stuck capture is given up");
        // The stuck one ends late; the new capture keeps the gate.
        gate.leave(first);
        assert!(!gate.enter(second + Duration::from_secs(1)));
        gate.leave(second);
        assert!(gate.enter(second + Duration::from_secs(1)));
    }

    #[test]
    fn every_known_key_maps_to_a_registrable_code() {
        let named = [
            "space",
            "tab",
            "enter",
            "escape",
            "backspace",
            "delete",
            "insert",
            "home",
            "end",
            "pageup",
            "pagedown",
            "left",
            "up",
            "right",
            "down",
            "arrowleft",
            "arrowup",
            "arrowright",
            "arrowdown",
            "printscreen",
            "menu",
            "pause",
            "capslock",
            "numlock",
            "scrolllock",
            "plus",
            "minus",
            "comma",
            "period",
            "slash",
            "backslash",
            "semicolon",
            "quote",
            "grave",
            "bracketleft",
            "bracketright",
            "f1",
            "f24",
            " ",
        ];
        let ascii = (b'!'..=b'~').map(|byte| char::from(byte).to_string());
        for key in named
            .iter()
            .map(|key| key.to_string())
            .chain(ascii)
            .chain(["е".to_string()])
        {
            let combo = with_key(&key);
            assert_eq!(combo.is_valid(), hotkey_for(&combo).is_ok(), "{key:?}");
        }
    }

    #[test]
    fn a_panicking_capture_does_not_stop_later_presses() {
        let (_updates, changes) = mpsc::channel::<HotkeyRequest>();
        let backend = FakeBackend::new();
        let pressed = Arc::clone(&backend.pressed);
        let (started, events) = mpsc::channel();
        let running = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&running);
        let loop_thread = thread::spawn(move || {
            run_hotkey_loop(
                backend,
                &changes,
                move |action| {
                    let _ = started.send(action.to_string());
                    if action == "panic" {
                        panic!("expected panic from a hotkey worker");
                    }
                },
                |_, _, _| {},
                Some(&stop),
            )
        });

        push_actions(&pressed, &["panic"]);
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)),
            Ok("panic".to_string()),
            "the panicking action never started"
        );
        // The worker unwinds and drops its capture guard; retry the next press
        // until it is accepted so a loaded CI box cannot lose the race.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            push_actions(&pressed, &["later"]);
            match events.recv_timeout(Duration::from_millis(50)) {
                Ok(action) => {
                    assert_eq!(action, "later");
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    assert!(
                        Instant::now() < deadline,
                        "the loop died with the panicking worker"
                    );
                }
                Err(error) => panic!("the event channel closed: {error}"),
            }
        }

        running.store(true, Ordering::SeqCst);
        assert_eq!(loop_thread.join().expect("loop thread"), LoopExit::Stopped);
    }

    #[test]
    fn a_blocked_capture_skips_repeats_and_accepts_a_later_press() {
        let (_updates, changes) = mpsc::channel::<HotkeyRequest>();
        let backend = FakeBackend::new();
        let pressed = Arc::clone(&backend.pressed);
        let (started, events) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let running = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&running);
        let loop_thread = thread::spawn(move || {
            run_hotkey_loop(
                backend,
                &changes,
                move |action| {
                    let _ = started.send(format!("start:{action}"));
                    if action == "block" {
                        if let Ok(released) = released.lock() {
                            let _ = released.recv();
                        }
                        let _ = started.send("end:block".to_string());
                    }
                },
                |_, _, _| {},
                Some(&stop),
            )
        });

        push_actions(&pressed, &["block"]);
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)),
            Ok("start:block".to_string())
        );
        push_actions(&pressed, &["repeat"]);
        assert_eq!(
            events.recv_timeout(Duration::from_millis(250)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "a queued repeat must not run a second capture concurrently"
        );

        release.send(()).expect("release the capture");
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)),
            Ok("end:block".to_string())
        );
        push_actions(&pressed, &["later"]);
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)),
            Ok("start:later".to_string()),
            "a press after the blocked capture must still arrive"
        );

        running.store(true, Ordering::SeqCst);
        assert_eq!(loop_thread.join().expect("loop thread"), LoopExit::Stopped);
    }
}
