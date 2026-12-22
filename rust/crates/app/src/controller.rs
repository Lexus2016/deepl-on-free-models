//! Application controller: the state machine the UI drives.
//!
//! Ported from `windows/deepl_ofm/controller.py`, including the fixes that came
//! out of its code review:
//!
//! * every job carries a **generation counter**, and a late result from an older
//!   generation is dropped instead of overwriting newer state;
//! * the previous job is cancelled **before** its cancel flag is replaced;
//! * workers never mutate shared state directly — they send [`AppEvent`]s and the
//!   controller applies them on its own thread of control;
//! * the translation cache key includes the style, the tone and the model;
//! * `clear_source` resets text, translation, metrics, detection and warnings;
//! * a failed request marks the backend `failed`; a missing model after Connect
//!   is a failure, not "connected";
//! * warm-up only runs for local providers (a cloud request at launch costs
//!   money).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use log::{debug, info, warn};
use serde_json::{json, Value};
use tokio::runtime::Runtime;

use ofm_config::{AppSettings, CatalogEntry, KeyCombo, ModelCatalog, Provider};
use ofm_docs::{DocumentKind, DocumentTranslator};
use ofm_i18n::{t, t_in, tf, AppLanguage, Language, LanguageTable};
use ofm_net::{CancelFlag, Translator};
use ofm_platform::hotkeys::{HotkeyChange, HotkeyRequest};
use ofm_platform::speech::Speaker;
use ofm_platform::startup::{StartupLocation, StartupStatus};
use ofm_store::{HistoryEntry, HistoryStore, SecretStore};
use ofm_text::{PromptBuilder, TranslationStyle, TranslationTone};

use crate::state::{AppEvent, AppState, BackendStatus, FileJob, FileJobState, WriteState};

/// Upper bound for the translated-text cache: one entry is enough.
type CacheKey = (String, String, String, String, String, String, bool);

/// Minimum gap between two streaming repaints of the result pane.
///
/// The engine emits a partial after every block; repainting on every token
/// would re-render Markdown dozens of times a second for no visible gain.
const PARTIAL_INTERVAL: Duration = Duration::from_millis(120);

/// Longest wait for the hotkey thread to answer a change of the shortcuts.
const HOTKEY_ANSWER: Duration = Duration::from_secs(3);

/// A capture older than this belongs to a press the user has given up on.
const STALE_CAPTURE: Duration = Duration::from_secs(8);

/// The clipboard and the selection of other programs.
///
/// Injected so that a test never reads or replaces the user's clipboard.
trait Desktop: Send + Sync {
    /// Clipboard content as Markdown, else as plain text.
    fn clipboard(&self) -> Option<String>;
    /// Replace the clipboard; `false` when it could not be written.
    fn copy(&self, text: &str, html: Option<&str>) -> bool;
    /// Text selected in the foreground program, after the keys of `shortcut`
    /// are up.
    fn selection(&self, shortcut: &KeyCombo) -> Option<String>;
}

/// The real desktop.
#[cfg_attr(test, allow(dead_code))]
struct SystemDesktop;

impl Desktop for SystemDesktop {
    fn clipboard(&self) -> Option<String> {
        ofm_platform::pasteboard::clipboard_markdown()
            .or_else(ofm_platform::pasteboard::clipboard_text)
    }

    fn copy(&self, text: &str, html: Option<&str>) -> bool {
        ofm_platform::pasteboard::set_clipboard_text(text, html, None).is_ok()
    }

    fn selection(&self, shortcut: &KeyCombo) -> Option<String> {
        ofm_platform::selection::capture(Duration::from_millis(900), shortcut)
    }
}

/// The part of a translation that is on its way to the pane.
#[derive(Default)]
struct Streamed {
    text: String,
    /// The text comes from the fallback provider.
    by_fallback: bool,
}

/// Everything the controller owns. Cloned as an `Arc` into every job.
struct Inner {
    runtime: Runtime,
    settings: RwLock<AppSettings>,
    state: RwLock<AppState>,
    history: HistoryStore,
    secrets: SecretStore,
    translator: Arc<Translator>,
    events: tokio::sync::broadcast::Sender<AppEvent>,
    speaker: Mutex<Speaker>,
    desktop: Box<dyn Desktop>,
    /// The thread that owns the global shortcuts, set by the shell.
    hotkeys: OnceLock<Sender<HotkeyRequest>>,
    /// The shortcuts are released while the user records a new one.
    hotkeys_released: AtomicBool,

    // translate tab
    cancel: Mutex<Option<CancelFlag>>,
    /// Serializes starting and cancelling a translation.
    ///
    /// Lock order: `translate_lock` is outermost, and the job lock `cancel` is
    /// never held while `state`, `settings` or `cache` is taken.  Callbacks
    /// take `cancel` and then `state`, the same outermost-first order.
    translate_lock: Mutex<()>,
    generation: AtomicU64,
    /// Everything the running job has translated. The pane is repainted less
    /// often, so this is what a stopped or failed job leaves behind. Written
    /// only while `cancel` is held.
    streamed: Mutex<Streamed>,
    debounce: AtomicU64,
    cache: Mutex<Option<CacheKey>>,
    /// The text whose finished translation is in the pane.
    result_source: Mutex<Option<String>>,

    // files tab
    file_cancel: Mutex<Option<CancelFlag>>,
    file_generation: AtomicU64,
    file_staging: Mutex<Option<PathBuf>>,

    // write tab
    write_cancel: Mutex<Option<CancelFlag>>,
    write_generation: AtomicU64,

    /// Where settings are persisted; `None` means the platform default.
    settings_path: Option<PathBuf>,

    /// Login-item backend; injectable so tests never touch the user profile.
    startup: StartupLocation,
}

/// The single entry point every frontend uses.
#[derive(Clone)]
pub struct AppController {
    inner: Arc<Inner>,
}

impl AppController {
    /// Create the controller: loads settings and history, starts the async
    /// runtime and prepares the translator.
    #[cfg(not(test))]
    pub fn new() -> Self {
        Self::build(None, StartupLocation::new(), Box::new(SystemDesktop))
    }

    /// In a test build there is no way to the real profile: this one is empty
    /// and temporary, with its own clipboard and login items.
    #[cfg(test)]
    pub fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "ofm-app-default-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        Self::with_directory(&directory)
    }

    /// Controller whose settings, history and secrets live in `directory`.
    ///
    /// Tests use this so they never read or write the real user profile. The
    /// login item is kept inside `directory` as well.
    pub fn with_directory(directory: &Path) -> Self {
        #[cfg(test)]
        let desktop = Box::new(tests_support::FakeDesktop::default());
        #[cfg(not(test))]
        let desktop = Box::new(SystemDesktop);
        Self::build(
            Some(directory.to_path_buf()),
            StartupLocation::with_root(directory),
            desktop,
        )
    }

    fn build(
        directory: Option<PathBuf>,
        startup: StartupLocation,
        desktop: Box<dyn Desktop>,
    ) -> Self {
        assert!(
            directory.is_some() || !cfg!(test),
            "a test must not open the real profile"
        );
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("ofm-worker")
            .build()
            .expect("could not start the DeepL-oFM worker runtime");

        let settings_path = directory
            .as_ref()
            .map(|dir| dir.join("settings.json"))
            .unwrap_or_else(AppSettings::default_path);
        let mut settings = match &directory {
            Some(_) => AppSettings::load_from(&settings_path),
            None => AppSettings::load(),
        };
        ofm_i18n::set_language(settings.interface_language);

        let history = match &directory {
            Some(dir) => HistoryStore::with_path(dir.join("history.json")),
            None => HistoryStore::new(),
        };
        let secrets = match &directory {
            Some(dir) => SecretStore::with_path(dir.join("secrets.json")),
            None => SecretStore::new(),
        };

        // API keys live in the OS secret store, never in settings.json.
        settings.api_key = secrets.read(&settings.provider.key_account());
        settings.fallback_api_key = secrets.read(&settings.fallback_provider.key_account());

        let initial = AppState {
            source_language: settings.last_source_code.clone(),
            target_language: settings.last_target_code.clone(),
            style: settings.last_style.clone(),
            tone: settings.last_tone.clone(),
            result_view: settings.result_view.clone(),
            history_error: history.has_storage_error(),
            settings: settings.clone(),
            ..AppState::default()
        };

        let (events, _) = tokio::sync::broadcast::channel(256);

        let controller = Self {
            inner: Arc::new(Inner {
                runtime,
                settings: RwLock::new(settings),
                state: RwLock::new(initial),
                history,
                secrets,
                translator: Arc::new(Translator::new()),
                events,
                speaker: Mutex::new(Speaker::new()),
                desktop,
                hotkeys: OnceLock::new(),
                hotkeys_released: AtomicBool::new(false),
                cancel: Mutex::new(None),
                translate_lock: Mutex::new(()),
                generation: AtomicU64::new(0),
                streamed: Mutex::default(),
                debounce: AtomicU64::new(0),
                cache: Mutex::new(None),
                result_source: Mutex::new(None),
                file_cancel: Mutex::new(None),
                file_generation: AtomicU64::new(0),
                file_staging: Mutex::new(None),
                write_cancel: Mutex::new(None),
                write_generation: AtomicU64::new(0),
                settings_path: directory.map(|dir| dir.join("settings.json")),
                startup,
            }),
        };
        // Read the real registration once so the settings dialog starts with
        // the platform state; `status()` never creates anything.
        controller.refresh_login_item();
        controller
    }

    // ------------------------------------------------------------- plumbing

    fn state_guard(&self) -> std::sync::RwLockReadGuard<'_, AppState> {
        self.inner
            .state
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn settings(&self) -> std::sync::RwLockReadGuard<'_, AppSettings> {
        self.inner
            .settings
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Mutate the settings, persist them and mirror the copy the UI renders.
    ///
    /// `AppState::settings` is a snapshot, so every write must update both or the
    /// dialog would show stale values after a chip click.
    fn update_settings(&self, mutate: impl FnOnce(&mut AppSettings)) -> AppSettings {
        let (snapshot, recovered, backup) = {
            let mut guard = self
                .inner
                .settings
                .write()
                .unwrap_or_else(|poison| poison.into_inner());
            let recovered = self.load_unread(&mut guard).is_some();
            mutate(&mut guard);
            let backup = self.persist(&guard);
            (guard.clone(), recovered, backup)
        };
        if recovered {
            self.show_settings(&snapshot);
        } else {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.settings = snapshot.clone();
        }
        self.report_backup(backup);
        snapshot
    }

    /// Put the user's settings in place of the defaults that stand in for a file
    /// which could not be read at launch. Returns the defaults when it did.
    ///
    /// Every write asks this first, or it would replace the file with defaults.
    fn load_unread(&self, settings: &mut AppSettings) -> Option<AppSettings> {
        let path = self.settings_path();
        let mut loaded = AppSettings::recover_from(&path)?;
        log::info!("the settings can be read now: {}", path.display());
        let secrets = &self.inner.secrets;
        loaded.api_key = secrets.read(&loaded.provider.key_account());
        loaded.fallback_api_key = secrets.read(&loaded.fallback_provider.key_account());
        Some(std::mem::replace(settings, loaded))
    }

    /// Show settings that replace all of the current ones.
    fn show_settings(&self, settings: &AppSettings) {
        ofm_i18n::set_language(settings.interface_language);
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.settings = settings.clone();
            state.result_view = settings.result_view.clone();
            state.style = settings.last_style.clone();
            state.tone = settings.last_tone.clone();
            state.source_language = settings.last_source_code.clone();
            state.target_language = settings.last_target_code.clone();
        }
        self.emit(AppEvent::Settings {
            value: Box::new(settings.clone()),
        });
        self.emit(AppEvent::InterfaceLanguage {
            value: settings.interface_language.code().to_string(),
        });
    }

    /// Tell the user where a settings file that could not be read is kept.
    fn report_backup(&self, backup: Option<PathBuf>) {
        let Some(backup) = backup else {
            return;
        };
        let notice = ofm_i18n::tf(
            "The settings file could not be read. A copy was kept: %@",
            &[&backup.display()],
        );
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.settings_notice = Some(notice);
        }
        self.emit(AppEvent::StateChanged);
    }

    fn settings_path(&self) -> PathBuf {
        self.inner
            .settings_path
            .clone()
            .unwrap_or_else(AppSettings::default_path)
    }

    /// Write the settings to the profile this controller was opened with.
    /// Returns the copy made of a file that could not be read.
    fn persist(&self, settings: &AppSettings) -> Option<PathBuf> {
        settings.save_to(&self.settings_path())
    }

    fn emit(&self, event: AppEvent) {
        let _ = self.inner.events.send(event);
    }

    /// Subscribe to state changes. The frontend calls this once.
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<AppEvent> {
        self.inner.events.subscribe()
    }

    /// Full state snapshot for the UI.
    pub fn state_snapshot(&self) -> AppState {
        self.state_guard().clone()
    }

    /// Short alias used by the desktop shell and the CLI.
    pub fn state(&self) -> AppState {
        self.state_snapshot()
    }

    fn set_backend_status(&self, status: BackendStatus, message: impl Into<String>) {
        let message = message.into();
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.backend_status = status.value().to_string();
            state.probe_message = message.clone();
        }
        self.emit(AppEvent::BackendStatus {
            value: status.value().to_string(),
        });
        self.emit(AppEvent::ProbeMessage { value: message });
    }

    fn report_error(&self, message: impl Into<String>) {
        let message = message.into();
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.error_message = Some(message.clone());
        }
        self.emit(AppEvent::Error { value: message });
    }

    // ------------------------------------------------------------ login item

    /// Read the current OS state, including changes made in Windows Settings.
    pub fn login_item_status(&self) -> StartupStatus {
        let status = self.inner.startup.status();
        let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
        if state.login_item_status != status.value() {
            state.login_item_status = status.value().to_string();
            state.login_item_error = None;
        }
        status
    }

    /// Read the platform's "Open at login" state and publish it.
    fn refresh_login_item(&self) {
        let status = self.inner.startup.status();
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.login_item_status = status.value().to_string();
            state.login_item_error = None;
        }
        self.emit(AppEvent::LoginItem {
            value: status.value().to_string(),
        });
    }

    /// Turn "Open at login" on or off.
    ///
    /// A platform failure is stored in `login_item_error` with the same
    /// "Could not change Open at login. %@" template as the macOS app instead of
    /// panicking; the status is re-read afterwards, because the system is the
    /// source of truth.
    pub fn set_login_item(&self, enabled: bool) {
        let outcome = self.inner.startup.set_enabled(enabled);
        let status = self.inner.startup.status();
        let error = match outcome {
            Err(failure) if login_item_mismatch(enabled, status) => Some(tf(
                "Could not change Open at login. %@",
                &[&failure.message],
            )),
            _ => None,
        };
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.login_item_status = status.value().to_string();
            state.login_item_error = error;
        }
        self.emit(AppEvent::LoginItem {
            value: status.value().to_string(),
        });
    }

    /// Open the system page where login items are approved.
    ///
    /// Returns `false` when the platform has no such page.
    pub fn open_login_item_settings(&self) -> bool {
        self.inner.startup.open_settings()
    }

    // --------------------------------------------------------------- tabs

    /// Switch the active tab.
    pub fn set_tab(&self, tab: &str) {
        if !matches!(tab, "translate" | "files" | "write" | "history") {
            return;
        }
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if state.tab == tab {
                return;
            }
            state.tab = tab.to_string();
        }
        self.emit(AppEvent::Tab {
            value: tab.to_string(),
        });
    }

    // -------------------------------------------------------- source text

    /// Replace the source text. Cancels a running job and schedules a new one
    /// when automatic translation is enabled.
    pub fn set_source_text(&self, text: &str) {
        let changed = {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if state.source_text == text {
                return;
            }
            state.source_text = text.to_string();
            if text.trim().is_empty() {
                state.translated_text.clear();
                state.warning_count = 0;
                state.completed = 0;
                state.total = 0;
                state.incomplete = false;
            }
            true
        };
        if !changed {
            return;
        }

        self.emit(AppEvent::SourceText {
            value: text.to_string(),
        });
        if text.trim().is_empty() {
            self.emit(AppEvent::TranslatedText {
                value: String::new(),
            });
            self.emit(AppEvent::Progress {
                completed: 0,
                total: 0,
            });
        }

        // A result for the previous text must never land in the pane.
        // Read the flags into locals first: `cancel` and `detect_language_now`
        // take the same lock, so holding a guard across the call would deadlock.
        let (translating, auto_source) = {
            let state = self.state_guard();
            (state.is_translating, state.source_language == "auto")
        };
        if translating {
            self.stop_translation(false);
        }
        if auto_source {
            self.detect_language_now();
        }
        self.schedule_translation();
    }

    /// Text currently in the source pane.
    pub fn source_text(&self) -> String {
        self.state_guard().source_text.clone()
    }

    /// Current translation.
    pub fn translated_text(&self) -> String {
        self.state_guard().translated_text.clone()
    }

    // ----------------------------------------------------------- languages

    /// Select the source language (`auto` allowed).
    pub fn set_source_language(&self, code: &str) {
        let Some(language) = LanguageTable::get(code) else {
            return;
        };
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if state.source_language == language.code {
                return;
            }
            state.source_language = language.code.to_string();
            if !language.is_auto() {
                state.detected_language = None;
            }
        }
        let code = language.code.to_string();
        self.update_settings(|settings| settings.last_source_code = code);
        self.emit_languages();
        if language.is_auto() {
            self.detect_language_now();
        }
        self.retranslate_if_possible();
    }

    /// Select the target language.
    pub fn set_target_language(&self, code: &str) {
        let Some(language) = LanguageTable::get(code) else {
            return;
        };
        if language.is_auto() {
            return;
        }
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if state.target_language == language.code {
                return;
            }
            state.target_language = language.code.to_string();
        }
        let code = language.code.to_string();
        self.update_settings(|settings| settings.last_target_code = code);
        self.emit_languages();
        self.retranslate_if_possible();
    }

    /// Swap the two languages and the two panes, then translate again.
    ///
    /// The texts change places only when the pane holds the finished translation
    /// of the current source. Half a translation, or one of a text that was
    /// edited since, must not replace what the user wrote.
    pub fn swap_languages(&self) {
        let (source, target) = {
            let state = self.state_guard();
            (state.source_language.clone(), state.target_language.clone())
        };

        let resolved_source = if source == "auto" {
            self.state_guard()
                .detected_language
                .clone()
                .unwrap_or_else(|| "en".to_string())
        } else {
            source
        };
        if resolved_source == target {
            return;
        }

        let translated_source = self
            .inner
            .result_source
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.source_language = target.clone();
            state.target_language = resolved_source.clone();
            state.detected_language = None;
            let finished = !state.is_translating
                && !state.incomplete
                && translated_source.as_deref() == Some(state.source_text.as_str());
            if finished && !state.translated_text.trim().is_empty() {
                let state = &mut *state;
                std::mem::swap(&mut state.source_text, &mut state.translated_text);
            }
        }
        let (new_source, new_target) = (target.clone(), resolved_source.clone());
        self.update_settings(|settings| {
            settings.last_source_code = new_source;
            settings.last_target_code = new_target;
        });

        let (text, translation) = {
            let state = self.state_guard();
            (state.source_text.clone(), state.translated_text.clone())
        };
        self.emit(AppEvent::SourceText { value: text });
        self.emit(AppEvent::TranslatedText { value: translation });
        self.emit(AppEvent::Detected {
            value: String::new(),
        });
        self.emit_languages();
        self.translate(true);
    }

    fn emit_languages(&self) {
        let state = self.state_guard();
        self.emit(AppEvent::Languages {
            source: state.source_language.clone(),
            target: state.target_language.clone(),
        });
    }

    fn detect_language_now(&self) {
        let text = self.state_guard().source_text.clone();
        let ui = self.settings().interface_language;
        if text.trim().is_empty() {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.detected_language = None;
            drop(state);
            self.emit(AppEvent::Detected {
                value: String::new(),
            });
            return;
        }
        let detected = LanguageTable::detect(&text, ui).map(|language| language.code.to_string());
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.detected_language = detected.clone();
        }
        self.emit(AppEvent::Detected {
            value: detected.unwrap_or_default(),
        });
    }

    /// Language actually used as the source: the selection, or the detection.
    fn resolved_source(&self) -> &'static Language {
        let state = self.state_guard();
        if state.source_language != "auto" {
            if let Some(language) = LanguageTable::get(&state.source_language) {
                return language;
            }
        }
        if let Some(code) = &state.detected_language {
            if let Some(language) = LanguageTable::get(code) {
                return language;
            }
        }
        &LanguageTable::AUTO
    }

    fn target_language(&self) -> &'static Language {
        let state = self.state_guard();
        LanguageTable::get(&state.target_language).unwrap_or(&LanguageTable::AUTO)
    }

    // ------------------------------------------------------- style / tone

    /// Select the translation style.
    pub fn set_style(&self, style: &str) {
        let Some(value) = TranslationStyle::from_value(style) else {
            return;
        };
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if state.style == value.value() {
                return;
            }
            state.style = value.value().to_string();
        }
        let label = value.value().to_string();
        self.update_settings(|settings| settings.last_style = label);
        self.emit(AppEvent::Style {
            value: value.value().to_string(),
        });
        self.retranslate_if_possible();
    }

    /// Select the translation tone.
    pub fn set_tone(&self, tone: &str) {
        let Some(value) = TranslationTone::from_value(tone) else {
            return;
        };
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if state.tone == value.value() {
                return;
            }
            state.tone = value.value().to_string();
        }
        let label = value.value().to_string();
        self.update_settings(|settings| settings.last_tone = label);
        self.emit(AppEvent::Tone {
            value: value.value().to_string(),
        });
        self.retranslate_if_possible();
    }

    fn style(&self) -> TranslationStyle {
        TranslationStyle::from_value(&self.state_guard().style).unwrap_or(TranslationStyle::Auto)
    }

    fn tone(&self) -> TranslationTone {
        TranslationTone::from_value(&self.state_guard().tone).unwrap_or(TranslationTone::Standard)
    }

    /// Select the result view mode: `preview`, `text` or `markdown`.
    pub fn set_result_view(&self, mode: &str) {
        if !matches!(mode, "preview" | "text" | "markdown") {
            return;
        }
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if state.result_view == mode {
                return;
            }
            state.result_view = mode.to_string();
        }
        let chosen = mode.to_string();
        self.update_settings(|settings| settings.set_result_view(&chosen));
        self.emit(AppEvent::ResultView {
            value: mode.to_string(),
        });
    }

    // ------------------------------------------------------------ clearing

    /// Clear the source, the translation and every metric.
    pub fn clear_source(&self) {
        self.stop_translation(false);
        self.inner.debounce.fetch_add(1, Ordering::SeqCst);
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.source_text.clear();
            state.translated_text.clear();
            state.error_message = None;
            state.warning_count = 0;
            state.completed = 0;
            state.total = 0;
            state.detected_language = None;
            state.tokens_per_second = None;
            state.last_duration_ms = None;
            state.using_fallback = false;
            state.incomplete = false;
        }
        *self.inner.cache.lock().unwrap_or_else(|p| p.into_inner()) = None;

        self.emit(AppEvent::SourceText {
            value: String::new(),
        });
        self.emit(AppEvent::TranslatedText {
            value: String::new(),
        });
        self.emit(AppEvent::Progress {
            completed: 0,
            total: 0,
        });
        self.emit(AppEvent::Detected {
            value: String::new(),
        });
        self.emit(AppEvent::Metrics);
    }

    // ---------------------------------------------------------- scheduling

    fn schedule_translation(&self) {
        // The two locks are never held at the same time: taking them in
        // different orders on different threads deadlocks under `std::RwLock`.
        let text = self.state_guard().source_text.clone();
        let (auto, delay) = {
            let settings = self.settings();
            (settings.auto_translate, settings.debounce)
        };
        if !auto || text.trim().is_empty() {
            return;
        }

        let token = self.inner.debounce.fetch_add(1, Ordering::SeqCst) + 1;
        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs_f64(delay.max(0.05))).await;
            if inner.debounce.load(Ordering::SeqCst) != token {
                return; // a newer keystroke superseded this schedule
            }
            translate_now(&inner, false);
        });
    }

    /// Translate again after an explicit language, style or tone change.
    ///
    /// This is not typing: the new pair must start at once, so it cancels the
    /// running job, drops a pending debounce token and starts immediately.
    /// `translate(true)` supersedes both, which also keeps the result pane
    /// from waiting for the keystroke delay.
    fn retranslate_if_possible(&self) {
        if self.state_guard().source_text.trim().is_empty() {
            return;
        }
        self.translate(true);
    }

    // -------------------------------------------------------- translation

    /// Start a translation. `force` supersedes a running job.
    pub fn translate(&self, force: bool) {
        if force {
            // A forced run also supersedes the pending keystroke timer.
            self.inner.debounce.fetch_add(1, Ordering::SeqCst);
        }
        translate_now(&self.inner, force);
    }

    /// Stop the running translation and keep what is already translated.
    pub fn cancel(&self) {
        self.stop_translation(true);
    }

    /// Stop the running translation. Without `keep_text` its text is for
    /// another source and disappears.
    fn stop_translation(&self, keep_text: bool) {
        // Same outer lock as `translate_now`, so a start cannot interleave with
        // this cancel.  The job lock is released before `state` is taken.
        let _start = self
            .inner
            .translate_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let streamed;
        {
            let mut cancel = self.inner.cancel.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(flag) = cancel.take() {
                flag.store(true, Ordering::SeqCst);
            }
            // Under the job lock, so no callback of the old job runs after it.
            self.inner.generation.fetch_add(1, Ordering::SeqCst);
            streamed = std::mem::take(
                &mut *self
                    .inner
                    .streamed
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
        self.inner.debounce.fetch_add(1, Ordering::SeqCst);
        let text = {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if !state.is_translating {
                return;
            }
            state.is_translating = false;
            state.translated_text = if keep_text {
                streamed.text
            } else {
                String::new()
            };
            state.incomplete = !state.translated_text.trim().is_empty();
            state.using_fallback = state.incomplete && streamed.by_fallback;
            state.completed = 0;
            state.total = 0;
            state.translated_text.clone()
        };
        self.emit(AppEvent::TranslatedText { value: text });
        self.emit(AppEvent::Translating { value: false });
        self.emit(AppEvent::Progress {
            completed: 0,
            total: 0,
        });
    }

    // ---------------------------------------------------------- clipboard

    /// Copy the translation in the flavour of the active view.
    ///
    /// # Errors
    ///
    /// A localised message when the clipboard did not take the text.
    pub fn copy_translation(&self) -> Result<(), String> {
        let (markdown, mode) = {
            let state = self.state_guard();
            (state.translated_text.clone(), state.result_view.clone())
        };
        if markdown.trim().is_empty() {
            return Ok(());
        }
        let (plain, html) = render_flavours(&markdown, &mode);
        self.copy(&plain, html.as_deref())?;
        self.emit(AppEvent::CopyFeedback {
            value: t("Translation copied").to_string(),
        });
        Ok(())
    }

    /// Copy the source text as it is.
    ///
    /// # Errors
    ///
    /// A localised message when the clipboard did not take the text.
    pub fn copy_source(&self) -> Result<(), String> {
        let text = self.state_guard().source_text.clone();
        if text.trim().is_empty() {
            return Ok(());
        }
        self.copy(&text, None)?;
        self.emit(AppEvent::CopyFeedback {
            value: t("Source text copied").to_string(),
        });
        Ok(())
    }

    /// Put any text on the clipboard.
    ///
    /// # Errors
    ///
    /// A localised message when the clipboard did not take the text.
    pub fn copy_text(&self, text: &str) -> Result<(), String> {
        self.copy(text, None)
    }

    fn copy(&self, text: &str, html: Option<&str>) -> Result<(), String> {
        if self.inner.desktop.copy(text, html) {
            return Ok(());
        }
        Err(t("Nothing was copied: another app is using the clipboard. Try again.").to_string())
    }

    /// Clipboard content as Markdown (rich text) or plain text.
    pub fn clipboard(&self) -> Option<String> {
        self.inner.desktop.clipboard()
    }

    /// Translate whatever the clipboard holds (rich text becomes Markdown).
    pub fn translate_clipboard(&self) {
        let text = self.clipboard().unwrap_or_default();
        if text.trim().is_empty() {
            self.report_error(t("The clipboard is empty."));
            return;
        }
        self.translate_captured(&text);
    }

    /// Capture the selection of the foreground app and translate it.
    pub fn translate_selection(&self) {
        if !ofm_platform::selection::is_supported() {
            self.report_error(t("Selected text is only captured on Windows."));
            return;
        }
        let started = Instant::now();
        let shortcut = self.settings().selection_hot_key.clone();
        let captured = self.inner.desktop.selection(&shortcut);
        if started.elapsed() >= STALE_CAPTURE {
            // The shortcuts were given back long ago; do not replace what the
            // user has been doing since.
            warn!(
                "dropping a selection that arrived after {:?}",
                started.elapsed()
            );
            return;
        }
        match captured {
            Some(text) if !text.trim().is_empty() => self.translate_captured(&text),
            _ => {
                self.set_tab("translate");
                self.report_error(t(
                    "Could not read the selection. Copy it manually and use Translate clipboard.",
                ));
            }
        }
    }

    /// Show and translate text that came from another program.
    fn translate_captured(&self, text: &str) {
        self.set_tab("translate");
        if self.source_text() == text {
            // The same text again is still an answer to the shortcut.
            self.emit(AppEvent::SourceText {
                value: text.to_string(),
            });
        }
        self.set_source_text(text);
        self.translate(true);
    }

    // -------------------------------------------------------------- speech

    /// Read the source or the translation aloud.
    pub fn speak(&self, target: &str) {
        // Resolve the source language *before* taking the snapshot guard:
        // `resolved_source` takes the same lock, and a recursive read on
        // `std::sync::RwLock` can deadlock.
        let source_code = self.resolved_source().code.to_string();
        let (text, code) = {
            let state = self.state_guard();
            if target == "source" {
                (state.source_text.clone(), source_code)
            } else {
                (state.translated_text.clone(), state.target_language.clone())
            }
        };
        if text.trim().is_empty() {
            return;
        }
        let voice = self.settings().speech_voice_id.clone();
        let started = self
            .inner
            .speaker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .speak(&text, &voice, &code);
        if started {
            {
                let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
                state.speaking = target.to_string();
            }
            self.emit(AppEvent::Speaking {
                value: target.to_string(),
            });
            self.watch_speech();
        }
    }

    /// Clear the "speaking" flag when the engine finishes by itself.
    ///
    /// The speech backends report no completion event, so the flag is polled;
    /// without this the speaker button stays lit forever.
    fn watch_speech(&self) {
        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            for _ in 0..120 {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let speaking = inner
                    .speaker
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_speaking();
                if speaking {
                    continue;
                }
                let was = {
                    let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
                    std::mem::take(&mut state.speaking)
                };
                if !was.is_empty() {
                    send(
                        &inner,
                        AppEvent::Speaking {
                            value: String::new(),
                        },
                    );
                }
                return;
            }
        });
    }

    /// Stop reading aloud.
    pub fn stop_speaking(&self) {
        self.inner
            .speaker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stop();
        let was = {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            std::mem::take(&mut state.speaking)
        };
        if !was.is_empty() {
            self.emit(AppEvent::Speaking {
                value: String::new(),
            });
        }
    }

    // ------------------------------------------------------------- backend

    /// Probe the configured server.
    pub fn check_connection(&self) {
        self.set_backend_status(BackendStatus::Checking, t("Connecting…"));
        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            let config = inner
                .settings
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .snapshot();
            match inner.translator.list_models(&config).await {
                Ok(models) => {
                    let configured = config.model.trim().to_string();
                    if !configured.is_empty() && !ofm_net::model_listed(&configured, &models) {
                        let message = missing_model_message(&configured, &models);
                        set_status(&inner, BackendStatus::Failed, message.clone());
                        send(&inner, AppEvent::Error { value: message });
                        return;
                    }
                    set_status(&inner, BackendStatus::Connected, t("Connected"));
                    if !models.is_empty() {
                        send(&inner, AppEvent::Models { value: models });
                    }
                }
                Err(error) => {
                    set_status(&inner, BackendStatus::Failed, error.message());
                }
            }
        });
    }

    /// Load the model list of the configured server and verify the selection.
    pub fn connect_and_load_models(&self) {
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.models_loading = true;
            state.models_error = None;
        }
        self.emit(AppEvent::ModelsLoading { value: true });

        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            let config = inner
                .settings
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .snapshot();
            let result = inner.translator.list_models(&config).await;

            let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.models_loading = false;
            drop(state);
            send(&inner, AppEvent::ModelsLoading { value: false });

            match result {
                Ok(models) => {
                    let configured = config.model.trim().to_string();
                    {
                        let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
                        state.provider_models = models.clone();
                    }
                    send(
                        &inner,
                        AppEvent::Models {
                            value: models.clone(),
                        },
                    );

                    if models.is_empty() {
                        let message = t("The server returned no models.").to_string();
                        set_state_error(&inner, Some(message.clone()));
                        set_status(&inner, BackendStatus::Failed, message);
                        return;
                    }
                    if !configured.is_empty() && !ofm_net::model_listed(&configured, &models) {
                        let message = missing_model_message(&configured, &models);
                        set_state_error(&inner, Some(message.clone()));
                        set_status(
                            &inner,
                            BackendStatus::Failed,
                            format!("Model “{configured}” not found"),
                        );
                        send(&inner, AppEvent::Error { value: message });
                        return;
                    }
                    set_state_error(&inner, None);
                    set_status(&inner, BackendStatus::Connected, t("Connected"));
                }
                Err(error) => {
                    let message = error.message();
                    set_state_error(&inner, Some(message.clone()));
                    set_status(&inner, BackendStatus::Failed, message.clone());
                    send(&inner, AppEvent::ModelsError { value: message });
                }
            }
        });
    }

    /// Load the model list of the fallback provider.
    pub fn load_fallback_models(&self) {
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.fallback_models_loading = true;
            state.fallback_models_error = None;
        }
        self.emit(AppEvent::FallbackModelsLoading { value: true });

        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            let config = inner
                .settings
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .fallback_probe_config();
            let result = inner.translator.list_models(&config).await;

            {
                let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
                state.fallback_models_loading = false;
            }
            send(&inner, AppEvent::FallbackModelsLoading { value: false });

            match result {
                Ok(models) => {
                    {
                        let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
                        state.fallback_models = models.clone();
                        state.fallback_models_error = None;
                    }
                    send(&inner, AppEvent::FallbackModels { value: models });
                }
                Err(error) => {
                    let message = error.message();
                    {
                        let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
                        state.fallback_models_error = Some(message.clone());
                    }
                    send(&inner, AppEvent::FallbackModelsError { value: message });
                }
            }
        });
    }

    /// Apply a catalogue entry: provider, base URL and model.
    pub fn apply_catalog_entry(&self, entry: &CatalogEntry) {
        let snapshot = self.update_settings(|settings| {
            settings.apply_catalog_entry(entry);
            // `apply_provider` clears the session key; the settings dialog and
            // the next request need the key of the provider now selected.
            settings.api_key = self.inner.secrets.read(&settings.provider.key_account());
        });
        self.emit(AppEvent::Settings {
            value: Box::new(snapshot),
        });
        self.connect_and_load_models();
    }

    /// Select a model by id, from the catalogue or discovered on the server.
    pub fn apply_model(&self, model_id: &str) {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return;
        }
        if let Some(entry) = ModelCatalog::entry(model_id) {
            self.apply_catalog_entry(entry);
            return;
        }
        let snapshot = self.update_settings(|settings| {
            // Remember the model per provider so switching providers does not
            // lose it (the catalogue path does this through `apply_provider`).
            let key = format!("model.{}", settings.provider.value());
            settings.remembered.insert(key, model_id.to_string());
            settings.model = model_id.to_string();
        });
        self.emit(AppEvent::Settings {
            value: Box::new(snapshot),
        });
        self.check_connection();
    }

    /// Record whether a global shortcut registered, for the Hot keys tab.
    ///
    /// `which` is `"clipboard"` or `"selection"`; `None` clears the message,
    /// which means the shortcut works.
    pub fn set_hotkey_message(&self, which: &str, message: Option<String>) {
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            let slot = if which == "selection" {
                &mut state.selection_hotkey_message
            } else {
                &mut state.hotkey_message
            };
            let next = message.unwrap_or_default();
            if *slot == next {
                return;
            }
            *slot = next;
        }
        self.emit(AppEvent::StateChanged);
    }

    /// Whether the app should live in the tray / menu bar.
    pub fn show_in_menu_bar(&self) -> bool {
        self.settings().show_in_menu_bar
    }

    /// Paths and storage backends, for the About section.
    pub fn diagnostics_json(&self) -> Value {
        json!({
            "settingsPath": self.settings_path().to_string_lossy(),
            "historyPath": self.inner.history.path().to_string_lossy(),
            "secretBackend": self.inner.secrets.backend_name(),
            "version": env!("CARGO_PKG_VERSION"),
            "interfaceLanguage": ofm_i18n::current_language().code(),
            "providerCount": Provider::all().len(),
            "catalogCount": ModelCatalog::entries().len(),
        })
    }

    // ------------------------------------------------------------ settings

    /// Replace the settings, persist them and apply the interface language.
    ///
    /// Three things happen beyond writing the file, and each one was a real bug
    /// in the Python port before it was fixed there:
    /// * API keys go to the secret store, never to `settings.json`;
    /// * switching the provider restores that provider's remembered base URL and
    ///   model instead of carrying the previous provider's values across;
    /// * the key field shows the key of the provider now selected.
    ///
    /// # Errors
    ///
    /// A localised message when a changed shortcut cannot be used. Nothing is
    /// saved then, and the previous shortcuts keep working.
    pub fn save_settings(&self, mut settings: AppSettings) -> Result<(), String> {
        if let Some(defaults) = self.recover_settings() {
            // The caller edited the defaults: apply only what it changed.
            settings = changes_applied(&defaults, &settings, &self.settings())?;
        }
        let current = self.settings().clone();
        self.install_hotkeys(&current, &settings)?;
        let provider_changed = settings.provider != current.provider;
        let fallback_changed = settings.fallback_provider != current.fallback_provider;

        if provider_changed {
            // `apply_provider` remembers the outgoing pair and restores the
            // incoming provider's own pair from memory.
            let mut memory = current.clone();
            memory.apply_provider(settings.provider, None);
            // The memory map lives in the settings that get written back.
            settings.remembered = memory.remembered.clone();
            // Restore each field the UI did not touch, independently: a dialog
            // usually echoes the new provider's base URL but leaves the model.
            if settings.model == current.model {
                settings.model = memory.model;
            }
            if settings.base_url == current.base_url {
                settings.base_url = memory.base_url;
            }
            // The dialog may still hold the *previous* provider's key: the
            // catalogue applies the provider before the form is repainted, so
            // saving would otherwise store (and send) an OpenRouter key as a
            // Groq key. A key that matches the outgoing account is dropped and
            // the incoming provider's stored key is loaded instead.
            let previous_key = if current.api_key.trim().is_empty() {
                self.inner
                    .secrets
                    .read(&current.provider.key_account())
                    .trim()
                    .to_string()
            } else {
                current.api_key.trim().to_string()
            };
            let incoming_key = settings.api_key.trim();
            let carried_over = !incoming_key.is_empty() && incoming_key == previous_key;
            if incoming_key.is_empty() || carried_over || settings.api_key == current.api_key {
                settings.api_key = self.inner.secrets.read(&settings.provider.key_account());
            }
        }

        if fallback_changed {
            let mut memory = current.clone();
            memory.apply_fallback_provider(settings.fallback_provider, None);
            settings.remembered = memory.remembered.clone();
            if settings.fallback_model == current.fallback_model {
                settings.fallback_model = memory.fallback_model;
            }
            if settings.fallback_base_url == current.fallback_base_url {
                settings.fallback_base_url = memory.fallback_base_url;
            }
            // Same rule as the primary key: the dialog may still show the
            // previous fallback provider's key text, which must not be stored
            // under the newly selected fallback provider.
            let previous_fallback_key = if current.fallback_api_key.trim().is_empty() {
                self.inner
                    .secrets
                    .read(&current.fallback_provider.key_account())
                    .trim()
                    .to_string()
            } else {
                current.fallback_api_key.trim().to_string()
            };
            let incoming_fallback_key = settings.fallback_api_key.trim();
            let carried_over =
                !incoming_fallback_key.is_empty() && incoming_fallback_key == previous_fallback_key;
            if carried_over
                || settings.fallback_api_key.trim().is_empty()
                || settings.fallback_api_key == current.fallback_api_key
            {
                settings.fallback_api_key = self
                    .inner
                    .secrets
                    .read(&settings.fallback_provider.key_account());
            }
        }

        // Keep the outgoing keys when the provider changed, then store the new ones.
        if provider_changed {
            self.store_key(current.provider, &current.api_key);
        }
        if fallback_changed {
            self.store_key(current.fallback_provider, &current.fallback_api_key);
        }
        // The file comes first: when it cannot be written, the running
        // settings, the keys and the shortcuts stay as they were, so a retry
        // sees the same changes and Cancel really cancels.
        let backup = match settings.try_save_to(&self.settings_path()) {
            Ok(backup) => backup,
            Err(error) => {
                warn!("cannot save the settings: {error}");
                let _ = self.install_hotkeys(&settings, &current);
                self.set_hotkey_recording(false);
                return Err(t("The settings could not be saved.").to_string());
            }
        };

        if settings.fallback_provider == settings.provider {
            // Both slots share one secret account. The primary key is
            // authoritative; an empty fallback field must never delete it, or
            // authorisation is gone after a restart.
            let key = if settings.api_key.trim().is_empty() {
                &settings.fallback_api_key
            } else {
                &settings.api_key
            };
            let cleared = !provider_changed && !current.api_key.trim().is_empty();
            self.replace_key(settings.provider, key, cleared);
        } else {
            let cleared = !provider_changed && !current.api_key.trim().is_empty();
            self.replace_key(settings.provider, &settings.api_key, cleared);
            let cleared = !fallback_changed && !current.fallback_api_key.trim().is_empty();
            self.replace_key(
                settings.fallback_provider,
                &settings.fallback_api_key,
                cleared,
            );
        }

        {
            let mut guard = self
                .inner
                .settings
                .write()
                .unwrap_or_else(|p| p.into_inner());
            *guard = settings.clone();
        }
        self.show_settings(&settings);
        self.report_backup(backup);
        self.set_hotkey_recording(false);
        self.check_connection();
        Ok(())
    }

    /// [`Self::load_unread`] outside of a write.
    fn recover_settings(&self) -> Option<AppSettings> {
        let (defaults, loaded) = {
            let mut guard = self
                .inner
                .settings
                .write()
                .unwrap_or_else(|p| p.into_inner());
            (self.load_unread(&mut guard)?, guard.clone())
        };
        self.show_settings(&loaded);
        Some(defaults)
    }

    /// Check a changed pair of shortcuts and hand it to the shell.
    ///
    /// Shortcuts the dialog did not touch are not judged, so a stored one that
    /// does not work cannot block every other setting.
    fn install_hotkeys(&self, current: &AppSettings, next: &AppSettings) -> Result<(), String> {
        let pair =
            |settings: &AppSettings| (settings.hot_key.clone(), settings.selection_hot_key.clone());
        if pair(current) == pair(next) {
            return Ok(());
        }
        for (old, new) in [
            (&current.hot_key, &next.hot_key),
            (&current.selection_hot_key, &next.selection_hot_key),
        ] {
            if old != new && !new.is_valid() {
                return Err(if new.has_ctrl_or_alt() {
                    t("This key cannot be used in a global shortcut.").to_string()
                } else {
                    t("This shortcut needs Ctrl or Alt.").to_string()
                });
            }
        }
        let Some(requests) = self.inner.hotkeys.get() else {
            return Ok(());
        };
        let (reply, answer) = std::sync::mpsc::channel();
        let sent = requests.send(HotkeyRequest::Install(HotkeyChange {
            clipboard: next.hot_key.clone(),
            selection: next.selection_hot_key.clone(),
            reply: Some(reply),
        }));
        let failed = || t("Global shortcuts could not be started.").to_string();
        sent.map_err(|_| failed())?;
        answer.recv_timeout(HOTKEY_ANSWER).map_err(|_| failed())?
    }

    /// Connect the thread that owns the global shortcuts.
    pub fn connect_hotkeys(&self, requests: Sender<HotkeyRequest>) {
        let _ = self.inner.hotkeys.set(requests);
    }

    /// Release the global shortcuts while the user records a new combination,
    /// or take them back. Returns when it is done.
    ///
    /// Windows never delivers a registered combination to a window. The owning
    /// thread takes the shortcuts back by itself after a minute.
    pub fn set_hotkey_recording(&self, active: bool) {
        let released = self.inner.hotkeys_released.swap(active, Ordering::SeqCst);
        if !active && !released {
            return;
        }
        let Some(requests) = self.inner.hotkeys.get() else {
            return;
        };
        let (reply, answer) = std::sync::mpsc::channel();
        let request = HotkeyRequest::Record {
            active,
            reply: Some(reply),
        };
        if requests.send(request).is_err() || answer.recv_timeout(HOTKEY_ANSWER).is_err() {
            warn!("the hotkey thread did not answer (recording: {active})");
        }
    }

    /// Apply a partial settings object coming from the frontend.
    ///
    /// The incoming object is merged over the current settings on the **wire**
    /// representation (camelCase), so fields the dialog does not own — the
    /// per-provider memory, the stored keys — survive a partial save.
    ///
    /// # Errors
    ///
    /// See [`Self::save_settings`]. A payload that is not a settings object
    /// changes nothing and is an error too.
    pub fn save_settings_json(&self, value: &Value) -> Result<(), String> {
        let updated = value
            .as_object()
            .ok_or_else(not_saved)
            .and_then(|changes| with_changes(&self.settings(), changes))?;
        self.save_settings(updated)
    }

    /// Switch the interface language.
    pub fn set_interface_language(&self, language: AppLanguage) {
        if self.settings().interface_language == language {
            return;
        }
        self.update_settings(|settings| settings.interface_language = language);
        ofm_i18n::set_language(language);
        self.emit(AppEvent::InterfaceLanguage {
            value: language.code().to_string(),
        });
    }

    // --------------------------------------------------------------- files

    /// Select a file without sending it to the configured provider.
    pub fn select_file(&self, path: &Path) -> Result<(), String> {
        let kind =
            DocumentKind::from_path(path).ok_or_else(|| t("This file type is not supported."))?;
        let metadata = std::fs::metadata(path)
            .ok()
            .filter(|metadata| metadata.is_file())
            .ok_or_else(|| t("The file could not be read."))?;
        self.clear_file_job();
        let mut job = FileJob::new(path, kind.value(), metadata.len());
        job.state = FileJobState::Ready.value().to_owned();
        self.inner
            .state
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .file_job = Some(job.clone());
        self.emit(AppEvent::FileJob {
            value: Some(Box::new(job)),
        });
        Ok(())
    }

    /// Start translating a document.
    ///
    /// `target_code` is the Files tab's own choice; when it is `None` the
    /// Translate tab's target is used. The Files tab keeps its selection local
    /// so choosing German there does not silently change the other tab.
    pub fn start_file_translation(&self, path: &Path, target_code: Option<&str>) {
        self.translate_document(path, None, target_code);
    }

    /// Translate with source and target chosen in the Files tab.
    /// Перекладає з мовами, які вибрано у вкладці файлів.
    pub fn translate_document(
        &self,
        path: &Path,
        source_code: Option<&str>,
        target_code: Option<&str>,
    ) {
        let Some(kind) = DocumentKind::from_path(path) else {
            self.report_error(t("This file type is not supported."));
            return;
        };
        let config = self.settings().snapshot();
        if config.model.trim().is_empty() {
            self.report_error(t("Choose a model in Settings."));
            return;
        }

        // A new document replaces the current one.
        if let Some(flag) = self
            .inner
            .file_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            flag.store(true, Ordering::SeqCst);
        }
        self.discard_staging();

        let generation = self.inner.file_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
        *self
            .inner
            .file_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&cancel));

        let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        let job = FileJob::new(path, kind.value(), size);
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.file_job = Some(job.clone());
        }
        self.emit(AppEvent::FileJob {
            value: Some(Box::new(job)),
        });

        let inner = Arc::clone(&self.inner);
        let target = target_code
            .and_then(LanguageTable::get)
            .copied()
            .unwrap_or_else(|| *self.target_language());
        let explicit_source = source_code
            .filter(|code| *code != "auto")
            .and_then(LanguageTable::get)
            .copied();
        let source_explicit = explicit_source.is_some();
        let ui_language = self.settings().interface_language;
        let style = self.style();
        let tone = self.tone();
        let path = path.to_path_buf();
        let fallback = self.settings().fallback_config();

        // Reading, translating and rewriting a document is synchronous and can
        // take seconds: run it on the blocking pool so the async workers stay free.
        self.inner.runtime.spawn_blocking(move || {
            let staging = match create_staging_folder(generation) {
                Ok(folder) => folder,
                Err(error) => {
                    file_failed(
                        &inner,
                        generation,
                        format!("could not create a temporary folder: {error}"),
                    );
                    return;
                }
            };

            let read = DocumentTranslator::read(&path);
            let document = match read {
                Ok(document) => document,
                Err(error) => {
                    let _ = std::fs::remove_dir_all(&staging);
                    file_failed(&inner, generation, error.message());
                    return;
                }
            };
            if cancel.load(Ordering::SeqCst) {
                let _ = std::fs::remove_dir_all(&staging);
                return;
            }
            let source = explicit_source
                .or_else(|| document.detect_language(ui_language).copied())
                .unwrap_or(LanguageTable::AUTO);

            file_update(&inner, generation, |job| {
                if !cancel.load(Ordering::SeqCst) {
                    job.state = FileJobState::Translating.value().to_string();
                }
                job.detected_source =
                    (!source_explicit && source.code != "auto").then(|| source.code.to_owned());
            });

            let out_path = staging.join(
                DocumentTranslator::suggested_path(&path, &target)
                    .file_name()
                    .map(|name| name.to_owned())
                    .unwrap_or_else(|| std::ffi::OsString::from("translated.txt")),
            );

            let handle = tokio::runtime::Handle::current();
            let translator = Arc::clone(&inner.translator);
            let progress = Arc::new(Mutex::new(FileProgress::default()));

            let translation_progress = Arc::clone(&progress);
            let mut translate = |paragraph: &str| -> Result<String, String> {
                let mut done = translation_progress
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                if cancel.load(Ordering::SeqCst) || done.error.is_some() {
                    return done.keep_source(paragraph);
                }
                let request = ofm_net::TranslateRequest {
                    text: paragraph,
                    source: &source,
                    source_explicit,
                    target: &target,
                    style,
                    tone,
                    config: &config,
                    fallback: fallback.as_ref(),
                    cancel: Some(Arc::clone(&cancel)),
                    on_progress: None,
                    on_partial: None,
                    fallback_shown: None,
                };
                match handle.block_on(translator.translate(request)) {
                    Ok(output) => {
                        done.translated |= !output.unchanged;
                        done.warnings += output.warnings;
                        done.used_fallback |= output.used_fallback;
                        done.error = output.interrupted_by.map(|error| error.message());
                        Ok(output.text)
                    }
                    // The server works, the model just cannot do this paragraph.
                    Err(error) if error.kind == ofm_net::ErrorKind::Empty => {
                        done.warnings += 1;
                        done.rejection.get_or_insert_with(|| error.message());
                        Ok(paragraph.to_string())
                    }
                    Err(error) if error.kind == ofm_net::ErrorKind::Cancelled => {
                        done.keep_source(paragraph)
                    }
                    Err(error) => {
                        done.error = Some(error.message());
                        done.keep_source(paragraph)
                    }
                }
            };

            let progress_inner = Arc::clone(&inner);
            let progress_cancel = Arc::clone(&cancel);
            let progress_state = Arc::clone(&progress);
            let on_progress = move |completed: usize, total: usize| {
                let stopped = progress_cancel.load(Ordering::SeqCst)
                    || progress_state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .error
                        .is_some();
                if !stopped {
                    file_progress(&progress_inner, generation, completed, total);
                }
            };

            // The closure watches the cancel flag: a stopped job still writes
            // the paragraphs it has finished.
            let result = DocumentTranslator::write(
                &document,
                &out_path,
                &mut translate,
                Some(&on_progress),
                None,
            );
            let mut done = std::mem::take(&mut *progress.lock().unwrap_or_else(|p| p.into_inner()));
            let stopped = cancel.load(Ordering::SeqCst);
            if !done.translated && done.error.is_none() {
                done.error = done.rejection.take();
            }
            // A document of numbers and addresses is finished as it is.
            let usable = done.translated || (done.error.is_none() && !stopped);

            match result {
                Ok(written) if usable => {
                    let label = if done.used_fallback {
                        fallback_label(&inner)
                    } else {
                        String::new()
                    };
                    // Only the current job may own the staging folder, or a
                    // superseded job leaks it and a stale path could be saved.
                    if inner.file_generation.load(Ordering::SeqCst) == generation {
                        *inner.file_staging.lock().unwrap_or_else(|p| p.into_inner()) =
                            Some(staging.clone());
                        file_finished(&inner, generation, &written, done, stopped, label);
                    } else {
                        let _ = std::fs::remove_dir_all(&staging);
                    }
                }
                outcome => {
                    let _ = std::fs::remove_dir_all(&staging);
                    if stopped {
                        file_cancelled(&inner, generation);
                    } else {
                        let message = done
                            .error
                            .or_else(|| outcome.err().map(|error| error.message()))
                            .unwrap_or_else(|| t("The file could not be translated.").to_string());
                        file_failed(&inner, generation, message);
                    }
                }
            }
        });
    }

    /// Stop the document translation.
    pub fn cancel_file_translation(&self) {
        if let Some(flag) = self
            .inner
            .file_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            flag.store(true, Ordering::SeqCst);
        }
        // The generation stays: the worker still delivers the paragraphs it has
        // finished as an incomplete document.
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            if let Some(job) = state.file_job.as_mut() {
                if !matches!(job.state.as_str(), "reading" | "translating" | "writing") {
                    return;
                }
                job.state = FileJobState::Cancelled.value().to_string();
                self.emit(AppEvent::FileJob {
                    value: Some(Box::new(job.clone())),
                });
            }
        }
    }

    /// Copy the staged result to the destination the user picked.
    ///
    /// The staged working copy is the only source: `job.output` never changes
    /// after the job finished, so saving twice always copies the translated
    /// document, not the destination of the previous save (which the user may
    /// have moved or edited).
    pub fn save_translated_file(&self, destination: &Path) {
        let Some(job) = self.state_guard().file_job.clone() else {
            return;
        };
        let Some(staged) = job.output.as_ref().map(PathBuf::from) else {
            return;
        };
        if !staged.is_file() {
            self.report_error(t("The file could not be translated."));
            return;
        }

        match copy_atomically(&staged, destination) {
            Ok(()) => {
                self.update_file_job(|job| {
                    job.saved_path = Some(destination.to_string_lossy().into_owned());
                    job.result_name = destination
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned());
                    job.save_error = None;
                });
                self.emit(AppEvent::CopyFeedback {
                    value: t("Saved").to_string(),
                });
            }
            Err(error) => {
                let message = format!("{error}");
                self.update_file_job(|job| job.save_error = Some(message.clone()));
                self.report_error(message);
            }
        }
    }

    /// Forget the current document and delete its staged output.
    pub fn clear_file_job(&self) {
        if let Some(flag) = self
            .inner
            .file_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            flag.store(true, Ordering::SeqCst);
        }
        self.inner.file_generation.fetch_add(1, Ordering::SeqCst);
        self.discard_staging();
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.file_job = None;
        }
        self.emit(AppEvent::FileJob { value: None });
    }

    fn discard_staging(&self) {
        if let Some(folder) = self
            .inner
            .file_staging
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    fn update_file_job(&self, mutate: impl FnOnce(&mut FileJob)) {
        let job = {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            let Some(job) = state.file_job.as_mut() else {
                return;
            };
            mutate(job);
            job.refresh_percent();
            job.clone()
        };
        self.emit(AppEvent::FileJob {
            value: Some(Box::new(job)),
        });
    }

    // --------------------------------------------------------------- write

    /// Improve a draft. Without an explicit language the text is improved in the
    /// language it is written in, like the macOS app.
    pub fn write_text(&self, text: &str, target_code: &str) {
        if text.trim().is_empty() {
            return;
        }
        // Supersede the previous rewrite rather than dropping this request: a
        // user pressing Improve again expects the new draft to be handled.
        if self.state_guard().write.in_progress {
            self.cancel_write();
        }
        let config = self.settings().snapshot();
        if config.model.trim().is_empty() {
            self.report_error(t("Choose a model in Settings."));
            return;
        }

        let target = if target_code.is_empty() || target_code == "auto" {
            let ui = self.settings().interface_language;
            LanguageTable::detect(text, ui)
                .copied()
                .unwrap_or(*self.target_language())
        } else {
            *LanguageTable::get(target_code).unwrap_or(self.target_language())
        };

        if let Some(flag) = self
            .inner
            .write_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            flag.store(true, Ordering::SeqCst);
        }
        let generation = self.inner.write_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
        *self
            .inner
            .write_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&cancel));

        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.write = WriteState {
                in_progress: true,
                output: String::new(),
                error: None,
                detected_code: if target_code == "auto" {
                    Some(target.code.to_string())
                } else {
                    None
                },
                duration_ms: None,
                warnings: 0,
            };
        }
        self.emit_write();

        let inner = Arc::clone(&self.inner);
        let text = text.to_string();
        let fallback = self.settings().fallback_config();
        self.inner.runtime.spawn(async move {
            let started = Instant::now();
            // Stream the text into the pane while the model types, so a long
            // draft does not look frozen. One event per change is enough.
            let partial_inner = Arc::clone(&inner);
            let partial: ofm_net::PartialFn = Arc::new(move |chunk: &str| {
                // Sent under the lock that `cancel_write` takes: once it returns,
                // no chunk of the cancelled run can follow.
                let mut state = partial_inner
                    .state
                    .write()
                    .unwrap_or_else(|p| p.into_inner());
                if partial_inner.write_generation.load(Ordering::SeqCst) != generation
                    || state.write.output == chunk
                {
                    return;
                }
                state.write.output = chunk.to_string();
                send(
                    &partial_inner,
                    AppEvent::Write {
                        value: Box::new(state.write.clone()),
                    },
                );
            });
            let request = inner.translator.rewrite_with(
                &text,
                &target,
                &config,
                fallback.as_ref(),
                Some(Arc::clone(&cancel)),
                None,
                Some(partial),
            );
            let outcome = request.await;
            let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
            if inner.write_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            match outcome {
                Ok(output) => {
                    state.write = WriteState {
                        in_progress: false,
                        output: output.text,
                        error: if output.warnings == 0 {
                            None
                        } else {
                            Some(ofm_i18n::tf(
                                "Some paragraphs are still in the original language (%d).",
                                &[&output.warnings],
                            ))
                        },
                        detected_code: state.write.detected_code.clone(),
                        duration_ms: Some(
                            output
                                .duration_ms
                                .unwrap_or_else(|| started.elapsed().as_millis() as u64),
                        ),
                        warnings: output.warnings,
                    };
                }
                Err(error) if error.kind == ofm_net::ErrorKind::Cancelled => {
                    state.write.in_progress = false;
                    state.write.error = None;
                }
                Err(error) => {
                    state.write.in_progress = false;
                    state.write.error = Some(error.message());
                }
            }
            send(
                &inner,
                AppEvent::Write {
                    value: Box::new(state.write.clone()),
                },
            );
        });
    }

    /// Stop the running rewrite.
    pub fn cancel_write(&self) {
        if let Some(flag) = self
            .inner
            .write_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            flag.store(true, Ordering::SeqCst);
        }
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            self.inner.write_generation.fetch_add(1, Ordering::SeqCst);
            if !state.write.in_progress {
                return;
            }
            state.write.in_progress = false;
        }
        self.emit_write();
    }

    /// Drop a stale rewrite result (the draft changed under it).
    pub fn reset_write(&self) {
        self.cancel_write();
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.write = WriteState::default();
        }
        self.emit_write();
    }

    fn emit_write(&self) {
        let write = self.state_guard().write.clone();
        self.emit(AppEvent::Write {
            value: Box::new(write),
        });
    }

    // ------------------------------------------------------------- history

    /// Search the history (case-insensitive over both texts).
    ///
    /// An empty query returns everything, newest first.
    pub fn history_search(&self, query: &str) -> Vec<HistoryEntry> {
        if query.trim().is_empty() {
            self.inner.history.entries()
        } else {
            self.inner.history.search(query)
        }
    }

    /// Delete one entry.
    pub fn history_delete(&self, id: &str) {
        self.inner.history.remove(id);
        self.refresh_history();
    }

    /// Delete everything.
    pub fn history_clear(&self) {
        self.inner.history.clear();
        self.refresh_history();
    }

    /// Restore an entry into the Translate tab.
    pub fn load_history_entry(&self, id: &str) {
        // The in-flight translation would land on top of the restored entry.
        self.stop_translation(false);
        self.inner.debounce.fetch_add(1, Ordering::SeqCst);
        let Some(entry) = self
            .inner
            .history
            .entries()
            .into_iter()
            .find(|entry| entry.id == id)
        else {
            return;
        };

        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.source_text = entry.source_text.clone();
            state.translated_text = entry.translated_text.clone();
            state.source_language = entry.source_code.clone();
            state.target_language = entry.target_code.clone();
            state.style = entry.style.clone();
            state.tone = entry.tone.clone();
            state.last_duration_ms = Some(entry.duration_ms);
            state.tokens_per_second = None;
            state.error_message = None;
            state.warning_count = 0;
            state.incomplete = false;
            state.tab = "translate".to_string();
            state.detected_language = if entry.source_code == "auto" {
                let ui = self.settings().interface_language;
                LanguageTable::detect(&entry.source_text, ui)
                    .map(|language| language.code.to_string())
            } else {
                None
            };
        }
        let (source_code, target_code) = (entry.source_code.clone(), entry.target_code.clone());
        let (style_value, tone_value) = (entry.style.clone(), entry.tone.clone());
        self.update_settings(|settings| {
            settings.last_source_code = source_code;
            settings.last_target_code = target_code;
            settings.last_style = style_value;
            settings.last_tone = tone_value;
        });
        *self.inner.cache.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self
            .inner
            .result_source
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(entry.source_text);

        let state = self.state_guard().clone();
        self.emit(AppEvent::SourceText {
            value: state.source_text,
        });
        self.emit(AppEvent::TranslatedText {
            value: state.translated_text,
        });
        self.emit(AppEvent::Languages {
            source: state.source_language,
            target: state.target_language,
        });
        self.emit(AppEvent::Style { value: state.style });
        self.emit(AppEvent::Tone { value: state.tone });
        self.emit(AppEvent::Detected {
            value: state.detected_language.unwrap_or_default(),
        });
        self.emit(AppEvent::Metrics);
        self.emit(AppEvent::Tab {
            value: "translate".to_string(),
        });
    }

    fn refresh_history(&self) {
        let error = self.inner.history.has_storage_error();
        {
            let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
            state.history_error = error;
        }
        self.emit(AppEvent::History);
    }

    /// API key of the configured provider, read from the secret store.
    pub fn provider_api_key(&self) -> String {
        let provider = self.settings().provider;
        self.inner.secrets.read(&provider.key_account())
    }

    /// Store the key of `provider` in the OS secret store, unless it is blank.
    fn store_key(&self, provider: Provider, key: &str) {
        if !key.trim().is_empty() {
            self.inner.secrets.write(&provider.key_account(), key);
        }
    }

    /// Store a key, or delete the stored one when the user `cleared` the field.
    ///
    /// A field that was blank all along proves nothing: the store may have been
    /// locked when the key was read, and the key must survive that.
    fn replace_key(&self, provider: Provider, key: &str, cleared: bool) {
        if key.trim().is_empty() && cleared {
            self.inner.secrets.delete(&provider.key_account());
        } else {
            self.store_key(provider, key);
        }
    }

    /// Store the API key of the configured provider.
    pub fn set_provider_api_key(&self, key: &str) {
        let provider = self.settings().provider;
        self.replace_key(provider, key, true);
        let snapshot = {
            let mut settings = self
                .inner
                .settings
                .write()
                .unwrap_or_else(|p| p.into_inner());
            settings.api_key = key.to_string();
            settings.clone()
        };
        let mut state = self.inner.state.write().unwrap_or_else(|p| p.into_inner());
        state.settings = snapshot;
    }

    /// Warm the model up at launch, but only for a local provider.
    pub fn warm_up(&self) {
        let (enabled, config, provider) = {
            let settings = self.settings();
            (
                settings.warm_up_on_launch,
                settings.snapshot(),
                settings.provider,
            )
        };
        if !enabled || !provider.is_local() || config.model.trim().is_empty() {
            return;
        }
        self.set_backend_status(BackendStatus::Warming, t("Loading the translator…"));
        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            let ok = inner.translator.warm_up(&config).await;
            if ok {
                set_status(&inner, BackendStatus::Connected, t("Connected"));
            }
        });
    }

    /// The backend configuration the translator should use right now.
    pub fn backend_config(&self) -> ofm_config::BackendConfig {
        self.settings().snapshot()
    }

    /// Models the configured server offers.
    pub async fn fetch_models(&self) -> Result<Vec<String>, ofm_net::TranslationError> {
        let config = self.backend_config();
        self.inner.translator.list_models(&config).await
    }

    /// Voices the system speech engine offers as `(id, label)` pairs.
    pub fn voices(&self) -> Vec<(String, String)> {
        self.inner
            .speaker
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .voices()
    }

    /// The prompt that would be sent for this style, tone and target.
    pub fn prompt_preview_for(&self, style: &str, tone: &str, target_code: &str) -> String {
        let target = LanguageTable::get(target_code).unwrap_or(&LanguageTable::AUTO);
        PromptBuilder::preview(
            TranslationStyle::from_value(style).unwrap_or(TranslationStyle::Auto),
            TranslationTone::from_value(tone).unwrap_or(TranslationTone::Standard),
            target.english_name,
            "Hello, world!",
        )
    }

    /// Every interface string for the active language, as a JSON object.
    ///
    /// The frontend renders English keys, so it can translate itself by looking
    /// each label up in this map and falling back to the key.
    pub fn translations_json(&self) -> Value {
        Self::translations_in(ofm_i18n::current_language())
    }

    fn translations_in(language: AppLanguage) -> Value {
        let mut map = serde_json::Map::with_capacity(384);
        for (key, value) in ofm_i18n::catalogue(language) {
            map.insert(key.to_string(), Value::String(value.to_string()));
        }
        Value::Object(map)
    }

    /// Settings as JSON for the frontend (camelCase wire format).
    pub fn settings_json(&self) -> Value {
        serde_json::to_value(self.settings().clone()).unwrap_or_else(|_| json!({}))
    }

    /// Catalogue as JSON for the frontend.
    #[allow(dead_code)]
    pub fn catalog_json() -> Value {
        Value::Array(
            ModelCatalog::entries()
                .iter()
                .map(|entry| {
                    json!({
                        "name": entry.name,
                        "modelId": entry.model_id,
                        "provider": entry.provider.title(),
                        "providerValue": entry.provider.value(),
                        "size": entry.size,
                        "languages": entry.languages,
                        "note": entry.note,
                        "installCommand": entry.install_command,
                        "badges": entry.badges,
                        "isFree": entry.is_free,
                    })
                })
                .collect(),
        )
    }

    /// Prompt preview for the settings dialog.
    pub fn prompt_preview(&self) -> String {
        let target = self.target_language();
        PromptBuilder::preview(
            self.style(),
            self.tone(),
            target.english_name,
            "Hello, world!",
        )
    }
}

impl Default for AppController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The last owner is going away, so no worker can still need the staged
        // document. Remove it rather than leaking a temp folder on shutdown.
        if let Ok(folder) = self.file_staging.get_mut() {
            if let Some(folder) = folder.take() {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
    }
}

// ---------------------------------------------------------------- helpers

/// Shared state for the free functions below (they run inside jobs).
fn send(inner: &Arc<Inner>, event: AppEvent) {
    let _ = inner.events.send(event);
}

/// Whether the platform state contradicts the requested login-item state.
///
/// `RequiresApproval` is an acceptable outcome: the user has to approve the
/// item in System Settings, which is not a failure.
fn login_item_mismatch(enabled: bool, status: StartupStatus) -> bool {
    status != StartupStatus::RequiresApproval && enabled != (status == StartupStatus::Enabled)
}

fn set_status(inner: &Arc<Inner>, status: BackendStatus, message: impl Into<String>) {
    let message = message.into();
    {
        let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
        state.backend_status = status.value().to_string();
        state.probe_message = message.clone();
    }
    send(
        inner,
        AppEvent::BackendStatus {
            value: status.value().to_string(),
        },
    );
    send(inner, AppEvent::ProbeMessage { value: message });
}

fn set_state_error(inner: &Arc<Inner>, message: Option<String>) {
    {
        let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
        state.models_error = message.clone();
    }
    send(
        inner,
        AppEvent::ModelsError {
            value: message.unwrap_or_default(),
        },
    );
}

fn missing_model_message(model: &str, models: &[String]) -> String {
    let available = models
        .iter()
        .take(6)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    format!("Server responds, but model “{model}” is missing. Available: {available}.")
}

fn fallback_label(inner: &Arc<Inner>) -> String {
    let settings = inner.settings.read().unwrap_or_else(|p| p.into_inner());
    match settings.fallback_config() {
        Some(config) => format!("{} · {}", settings.fallback_provider.title(), config.model),
        None => String::new(),
    }
}

/// A unique temporary sibling of `destination`, in the same directory.
///
/// `destination.with_extension("part")` reused a fixed name: saving
/// `report.pdf` wrote `report.part` (destroying a file the user already had),
/// and two concurrent saves to one folder picked the same name. The name mixes
/// the pid, a process-wide counter and the sub-second clock, and the copy is
/// opened with `create_new`, so a collision can never overwrite anything.
fn temporary_sibling(destination: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "translation".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let unique = format!(
        ".{name}.ofm-{}-{}-{nanos}.part",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    parent.join(unique)
}

/// Copy `source` next to `destination`, fsync it and rename it into place.
///
/// The destination is never written directly, so a failure cannot truncate a
/// file the user picked; the temporary file is removed on every error.
fn copy_atomically(source: &Path, destination: &Path) -> std::io::Result<()> {
    let temporary = temporary_sibling(destination);
    let outcome = (|| {
        let mut from = std::fs::File::open(source)?;
        let mut to = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        std::io::copy(&mut from, &mut to)?;
        to.sync_all()?;
        drop(to);
        drop(from);
        std::fs::rename(&temporary, destination)
    })();
    if outcome.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    outcome
}

/// Create the staging folder for one document translation.
///
/// The generation alone is not unique enough: two controllers in one process
/// (tests, or a second window) start at generation 1 and would share a folder.
fn create_staging_folder(generation: u64) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let folder = std::env::temp_dir().join(format!(
        "deepl-ofm-{}-{}-{generation}-{nanos}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

fn file_update(inner: &Arc<Inner>, generation: u64, mutate: impl FnOnce(&mut FileJob)) {
    // Sent under the lock, so the events arrive in the order of the changes.
    let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
    if inner.file_generation.load(Ordering::SeqCst) != generation {
        return;
    }
    let Some(job) = state.file_job.as_mut() else {
        return;
    };
    mutate(job);
    job.refresh_percent();
    send(
        inner,
        AppEvent::FileJob {
            value: Some(Box::new(job.clone())),
        },
    );
}

fn file_progress(inner: &Arc<Inner>, generation: u64, completed: usize, total: usize) {
    file_update(inner, generation, |job| {
        job.completed = completed;
        job.total = total;
        if total > 0 && completed >= total {
            job.state = FileJobState::Writing.value().to_string();
        }
    });
}

/// What the paragraphs of one document have come to.
#[derive(Default)]
struct FileProgress {
    /// At least one paragraph was translated.
    translated: bool,
    warnings: usize,
    used_fallback: bool,
    /// Why the job cannot go on.
    error: Option<String>,
    /// Why the model could not translate a paragraph, though the server works.
    rejection: Option<String>,
}

impl FileProgress {
    /// After a stop or a failure the rest of the document stays as it is.
    ///
    /// An error ends the job at once when there is nothing worth writing.
    fn keep_source(&mut self, paragraph: &str) -> Result<String, String> {
        if !self.translated {
            return Err(self.error.clone().unwrap_or_default());
        }
        self.warnings += 1;
        Ok(paragraph.to_string())
    }
}

/// Publish a written document: complete, or marked as cut short.
fn file_finished(
    inner: &Arc<Inner>,
    generation: u64,
    output: &Path,
    done: FileProgress,
    stopped: bool,
    fallback_label: String,
) {
    let incomplete = stopped || done.error.is_some();
    file_update(inner, generation, |job| {
        let state = if stopped {
            FileJobState::Cancelled
        } else if done.error.is_some() {
            FileJobState::Failed
        } else {
            job.completed = job.total;
            FileJobState::Done
        };
        job.state = state.value().to_string();
        job.message = if stopped { None } else { done.error };
        job.incomplete = incomplete;
        job.output = Some(output.to_string_lossy().into_owned());
        job.result_name = Some(result_name(output, incomplete));
        job.warnings = done.warnings;
        job.fallback = done.used_fallback;
        job.fallback_label = fallback_label;
    });
}

/// Suggested file name; `report_uk_incomplete.docx` for a document cut short.
fn result_name(output: &Path, incomplete: bool) -> String {
    let part = |value: Option<&std::ffi::OsStr>| {
        value
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if !incomplete {
        return part(output.file_name());
    }
    let stem = part(output.file_stem());
    let extension = part(output.extension());
    format!("{stem}_incomplete.{extension}")
}

fn file_failed(inner: &Arc<Inner>, generation: u64, message: String) {
    file_update(inner, generation, |job| {
        job.state = FileJobState::Failed.value().to_string();
        job.message = Some(message);
    });
}

fn file_cancelled(inner: &Arc<Inner>, generation: u64) {
    file_update(inner, generation, |job| {
        job.state = FileJobState::Cancelled.value().to_string();
        job.completed = 0;
        job.total = 0;
    });
}

/// Start a translation for `inner`. Shared by the command and the debounce timer.
fn translate_now(inner: &Arc<Inner>, force: bool) {
    // Lock order: `translate_lock` is always outermost, and the job lock is
    // never held while `state`, `settings` or `cache` is acquired.  The old
    // version held `cancel` across all of them (and across every cache probe),
    // so any path that took `state` first would deadlock; serializing starts
    // with this lock removes that class instead of relying on the current call
    // graph staying in one order.
    let _start = inner
        .translate_lock
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (text, source_code, target_code, style_value, tone_value) = {
        let state = inner.state.read().unwrap_or_else(|p| p.into_inner());
        (
            state.source_text.clone(),
            state.source_language.clone(),
            state.target_language.clone(),
            state.style.clone(),
            state.tone.clone(),
        )
    };
    let (config, fallback, one_request) = {
        let settings = inner.settings.read().unwrap_or_else(|p| p.into_inner());
        (
            settings.snapshot(),
            settings.fallback_config(),
            settings.translate_in_one_request,
        )
    };

    if text.trim().is_empty() {
        return;
    }
    let translating = {
        let state = inner.state.read().unwrap_or_else(|p| p.into_inner());
        state.is_translating
    };
    if translating && !force {
        return;
    }

    // The cache key must include everything that changes the result.
    let key: CacheKey = (
        text.clone(),
        source_code.clone(),
        target_code.clone(),
        style_value.clone(),
        tone_value.clone(),
        config.model.clone(),
        one_request,
    );
    // A cache hit only means "the pane already shows this exact result". If the
    // text was cleared and retyped the pane is empty, so the request must run.
    let cached = !force
        && {
            let cache = inner.cache.lock().unwrap_or_else(|p| p.into_inner());
            cache.as_ref() == Some(&key)
        }
        && {
            let state = inner.state.read().unwrap_or_else(|p| p.into_inner());
            !state.translated_text.trim().is_empty()
        };
    if cached {
        return;
    }
    // From here on the pane no longer holds that result.
    *inner.cache.lock().unwrap_or_else(|p| p.into_inner()) = None;
    *inner
        .result_source
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = None;

    // Cancel the previous job before its flag is replaced.  Only the job lock
    // is held here; the state write below happens after it is released.
    let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
    let generation;
    {
        let mut current_job = inner.cancel.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(flag) = current_job.take() {
            flag.store(true, Ordering::SeqCst);
        }
        generation = inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *current_job = Some(Arc::clone(&cancel));
        *inner.streamed.lock().unwrap_or_else(|p| p.into_inner()) = Streamed::default();
    }
    let error = config
        .model
        .trim()
        .is_empty()
        .then(|| t("Choose a model in Settings.").to_string());
    {
        let mut state = inner.state.write().unwrap_or_else(|p| p.into_inner());
        state.is_translating = error.is_none();
        state.translated_text.clear();
        state.error_message.clone_from(&error);
        state.warning_count = 0;
        state.completed = 0;
        state.total = 0;
        state.tokens_per_second = None;
        state.last_duration_ms = None;
        state.using_fallback = false;
        state.incomplete = false;
    }
    if let Some(value) = error {
        send(inner, AppEvent::TranslationFailed { value });
        return;
    }

    send(inner, AppEvent::Translating { value: true });
    send(
        inner,
        AppEvent::Progress {
            completed: 0,
            total: 0,
        },
    );

    let source_explicit = source_code != "auto";
    let source = if source_explicit {
        LanguageTable::get(&source_code)
            .copied()
            .unwrap_or(LanguageTable::AUTO)
    } else {
        let state = inner.state.read().unwrap_or_else(|p| p.into_inner());
        state
            .detected_language
            .as_deref()
            .and_then(LanguageTable::get)
            .copied()
            .unwrap_or(LanguageTable::AUTO)
    };
    let target = LanguageTable::get(&target_code)
        .copied()
        .unwrap_or(LanguageTable::AUTO);
    let style = TranslationStyle::from_value(&style_value).unwrap_or(TranslationStyle::Auto);
    let tone = TranslationTone::from_value(&tone_value).unwrap_or(TranslationTone::Standard);

    let worker = Arc::clone(inner);
    inner.runtime.spawn(async move {
        let started = Instant::now();
        let progress_worker = Arc::clone(&worker);
        let progress: ofm_net::ProgressFn = Arc::new(move |completed: usize, total: usize| {
            // A superseded job must not move the counters of the new one.
            let _current_job = progress_worker
                .cancel
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if progress_worker.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            {
                let mut state = progress_worker
                    .state
                    .write()
                    .unwrap_or_else(|p| p.into_inner());
                state.completed = completed;
                state.total = total;
            }
            send(&progress_worker, AppEvent::Progress { completed, total });
        });

        // Stream the result into the pane while the model types. This is a
        // preview only: history, metrics and warnings stay tied to the final
        // output, and a superseded generation must never repaint.
        let partial_worker = Arc::clone(&worker);
        let last_partial = Arc::new(Mutex::new(
            Instant::now()
                .checked_sub(PARTIAL_INTERVAL)
                .unwrap_or_else(Instant::now),
        ));
        let fallback_shown = Arc::new(AtomicBool::new(false));
        let by_fallback = Arc::clone(&fallback_shown);
        let partial: ofm_net::PartialFn = Arc::new(move |chunk: &str| {
            let _current_job = partial_worker
                .cancel
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if partial_worker.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            *partial_worker
                .streamed
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = Streamed {
                text: chunk.to_string(),
                by_fallback: by_fallback.load(Ordering::SeqCst),
            };
            {
                let mut last = last_partial.lock().unwrap_or_else(|p| p.into_inner());
                if !chunk.is_empty() && last.elapsed() < PARTIAL_INTERVAL {
                    return;
                }
                *last = Instant::now();
            }
            let changed = {
                let mut state = partial_worker
                    .state
                    .write()
                    .unwrap_or_else(|p| p.into_inner());
                if state.translated_text == chunk {
                    false
                } else {
                    state.translated_text = chunk.to_string();
                    true
                }
            };
            if changed {
                send(
                    &partial_worker,
                    AppEvent::TranslationPartial {
                        value: chunk.to_string(),
                    },
                );
            }
        });

        let request = ofm_net::TranslateRequest {
            text: &text,
            source: &source,
            source_explicit,
            target: &target,
            style,
            tone,
            config: &config,
            fallback: fallback.as_ref(),
            cancel: Some(Arc::clone(&cancel)),
            on_progress: Some(progress),
            on_partial: Some(partial),
            fallback_shown: Some(fallback_shown),
        };

        let outcome = worker.translator.translate_text(request, one_request).await;

        // A newer job superseded this one: drop the result silently.
        let current_job = worker.cancel.lock().unwrap_or_else(|p| p.into_inner());
        if worker.generation.load(Ordering::SeqCst) != generation {
            return;
        }

        *worker.streamed.lock().unwrap_or_else(|p| p.into_inner()) = Streamed::default();
        let outcome = match outcome {
            Ok(mut output) => match output.interrupted_by.take() {
                // Text and label belong to the same provider.
                Some(error) => Err((error, output.finished, output.used_fallback)),
                None => Ok(output),
            },
            Err(error) => Err((error, String::new(), false)),
        };

        match outcome {
            Ok(output) => {
                let duration = output
                    .duration_ms
                    .unwrap_or_else(|| started.elapsed().as_millis() as u64);
                {
                    let mut state = worker.state.write().unwrap_or_else(|p| p.into_inner());
                    state.translated_text = output.text.clone();
                    state.is_translating = false;
                    state.warning_count = output.warnings;
                    state.tokens_per_second = output.tokens_per_second;
                    state.last_duration_ms = Some(duration);
                    state.using_fallback = output.used_fallback;
                    if state.total == 0 {
                        state.completed = 0;
                    } else {
                        state.completed = state.total;
                    }
                }
                *worker.cache.lock().unwrap_or_else(|p| p.into_inner()) = Some(key);
                *worker
                    .result_source
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = Some(text.clone());

                send(
                    &worker,
                    AppEvent::TranslatedText {
                        value: output.text.clone(),
                    },
                );
                send(&worker, AppEvent::Translating { value: false });
                send(&worker, AppEvent::Metrics);

                if output.warnings > 0 {
                    let message = ofm_i18n::tf(
                        "Some paragraphs are still in the original language (%d).",
                        &[&output.warnings],
                    );
                    {
                        let mut state = worker.state.write().unwrap_or_else(|p| p.into_inner());
                        state.error_message = Some(message.clone());
                    }
                    send(&worker, AppEvent::Error { value: message });
                }
                drop(current_job);

                let keep_history = worker
                    .settings
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .keep_history;
                if keep_history && !output.text.trim().is_empty() {
                    let settings = worker.settings.read().unwrap_or_else(|p| p.into_inner());
                    let engine = if settings.model.trim().is_empty() {
                        settings.provider.title().to_string()
                    } else {
                        format!("{} · {}", settings.provider.title(), settings.model)
                    };
                    drop(settings);
                    let entry = HistoryEntry::create(
                        &text,
                        &output.text,
                        &source_code,
                        &target_code,
                        &style_value,
                        &tone_value,
                        &engine,
                        duration,
                    );
                    worker.history.add(entry);
                    let error = worker.history.has_storage_error();
                    {
                        let mut state = worker.state.write().unwrap_or_else(|p| p.into_inner());
                        state.history_error = error;
                    }
                    send(&worker, AppEvent::History);
                }
            }
            Err((error, finished, used_fallback)) => {
                // Only `stop_translation` cancels, and it moves the generation
                // on, so what arrives here is a failure. The part that is done
                // stays: the user can read it, copy it or start again.
                let message = error.message();
                {
                    let mut state = worker.state.write().unwrap_or_else(|p| p.into_inner());
                    state.is_translating = false;
                    state.translated_text = finished;
                    state.incomplete = !state.translated_text.trim().is_empty();
                    state.using_fallback = used_fallback && state.incomplete;
                    state.completed = 0;
                    state.total = 0;
                    state.error_message = Some(message.clone());
                }
                send(
                    &worker,
                    AppEvent::Error {
                        value: message.clone(),
                    },
                );
                send(
                    &worker,
                    AppEvent::TranslationFailed {
                        value: message.clone(),
                    },
                );
                if matches!(
                    error.kind,
                    ofm_net::ErrorKind::Connection
                        | ofm_net::ErrorKind::Server
                        | ofm_net::ErrorKind::RateLimit
                        | ofm_net::ErrorKind::Unauthorized
                        | ofm_net::ErrorKind::InvalidUrl
                ) {
                    set_status(&worker, BackendStatus::Failed, message);
                }
                send(&worker, AppEvent::Translating { value: false });
            }
        }
    });
}

fn not_saved() -> String {
    t("The settings could not be saved.").to_string()
}

/// `settings` with the fields of `changes`, both in the wire format.
fn with_changes(
    settings: &AppSettings,
    changes: &serde_json::Map<String, Value>,
) -> Result<AppSettings, String> {
    let mut merged = serde_json::to_value(settings).unwrap_or_else(|_| json!({}));
    if let Some(target) = merged.as_object_mut() {
        target.extend(changes.clone());
    }
    serde_json::from_value(merged).map_err(|error| {
        warn!("refusing a malformed settings payload: {error}");
        not_saved()
    })
}

/// What changed between `before` and `after`, applied to `settings`.
fn changes_applied(
    before: &AppSettings,
    after: &AppSettings,
    settings: &AppSettings,
) -> Result<AppSettings, String> {
    let wire = |settings| serde_json::to_value(settings).unwrap_or_else(|_| json!({}));
    let before = wire(before);
    let mut changes = match wire(after) {
        Value::Object(fields) => fields,
        _ => return Err(not_saved()),
    };
    changes.retain(|key, value| before.get(key.as_str()) != Some(value));
    with_changes(settings, &changes)
}

/// Plain text and (when the view is rich) HTML for the clipboard.
fn render_flavours(markdown: &str, mode: &str) -> (String, Option<String>) {
    match mode {
        "markdown" => (markdown.to_string(), None),
        "text" => (ofm_platform::markdown::to_plain(markdown), None),
        _ => (
            ofm_platform::markdown::to_plain(markdown),
            Some(ofm_platform::markdown::to_html(markdown)),
        ),
    }
}

/// Log a one-line summary; used by the desktop shell at startup.
pub fn describe(controller: &AppController) -> String {
    let settings = controller.settings();
    let summary = format!(
        "{} · {} · {}",
        settings.provider.title(),
        if settings.model.trim().is_empty() {
            "(no model)"
        } else {
            settings.model.as_str()
        },
        settings.interface_language.code()
    );
    debug!("controller ready: {summary}");
    summary
}

/// Convenience for the CLI and tests: a controller that never touches the network.
pub fn offline_controller(settings: AppSettings) -> AppController {
    let controller = AppController::new();
    if let Err(error) = controller.save_settings(settings) {
        warn!("could not apply the settings: {error}");
    }
    info!("offline controller ready");
    warn_if_cloud(&controller);
    controller
}

fn warn_if_cloud(controller: &AppController) {
    let settings = controller.settings();
    if !settings.provider.is_local() && settings.api_key.trim().is_empty() {
        info!(
            "cloud provider {} has no API key",
            settings.provider.title()
        );
    }
}

/// Catalogue of installable models as JSON.
pub fn catalog_json() -> Value {
    AppController::catalog_json()
}

/// Provider list with the metadata the settings dialog needs.
pub fn providers_json() -> Value {
    Value::Array(
        Provider::all()
            .iter()
            .map(|provider| {
                json!({
                    "value": provider.value(),
                    "title": provider.title(),
                    "baseUrl": provider.base_url(),
                    "kind": match provider.kind() {
                        ofm_config::BackendKind::Ollama => "ollama",
                        ofm_config::BackendKind::OpenAI => "openAI",
                    },
                    "isLocal": provider.is_local(),
                    "requiresKey": provider.requires_key(),
                    "keyUrl": provider.key_url(),
                    "detail": provider.detail(),
                })
            })
            .collect(),
    )
}

/// Interface languages for the settings dialog.
pub fn languages_json() -> Value {
    Value::Array(
        ofm_i18n::available_languages()
            .iter()
            .map(|language| {
                json!({
                    "code": language.code(),
                    "title": language.picker_title(),
                })
            })
            .collect(),
    )
}

/// The 38 translation languages for the pickers.
pub fn translation_languages_json() -> Value {
    let ui = ofm_i18n::current_language();
    Value::Array(
        LanguageTable::all()
            .iter()
            .map(|language| {
                json!({
                    "code": language.code,
                    "name": language.display_name(ui),
                    "englishName": language.english_name,
                    "isAuto": language.is_auto(),
                })
            })
            .collect(),
    )
}

/// Localised text for a catalogue key (used by the shell for menus).
pub fn localized(key: &str) -> String {
    t_in(key, ofm_i18n::current_language()).to_string()
}

/// Convenience wrapper used by the CLI to render a status line.
pub fn status_line(controller: &AppController) -> String {
    let state = controller.state();
    format!(
        "{} · {} · {}",
        state.backend_status, state.source_language, state.target_language
    )
}

/// Stand-ins for the parts of the system a test must not touch.
#[cfg(test)]
mod tests_support {
    use super::*;

    /// A clipboard and a selection that live in memory.
    #[derive(Clone, Default)]
    pub struct FakeDesktop {
        pub clipboard: Arc<Mutex<Option<String>>>,
        /// Another program holds the clipboard.
        pub locked: Arc<AtomicBool>,
    }

    impl Desktop for FakeDesktop {
        fn clipboard(&self) -> Option<String> {
            self.clipboard.lock().expect("clipboard").clone()
        }

        fn copy(&self, text: &str, _html: Option<&str>) -> bool {
            if self.locked.load(Ordering::SeqCst) {
                return false;
            }
            *self.clipboard.lock().expect("clipboard") = Some(text.to_string());
            true
        }

        fn selection(&self, _shortcut: &KeyCombo) -> Option<String> {
            self.clipboard()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings() -> AppSettings {
        let path =
            std::env::temp_dir().join(format!("ofm-app-test-{}-settings.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let settings = AppSettings {
            model: "hy-mt2:7b".to_string(),
            auto_translate: false,
            ..AppSettings::default()
        };
        settings.save_to(&path);
        settings
    }

    #[test]
    fn empty_text_is_not_translated() {
        let controller = AppController::new();
        controller.set_source_text("   ");
        controller.translate(true);
        let state = controller.state();
        assert!(!state.is_translating);
        assert!(state.translated_text.is_empty());
    }

    #[test]
    fn missing_model_reports_an_error() {
        let controller = AppController::new();
        controller
            .save_settings({
                let mut settings = temp_settings();
                settings.model.clear();
                settings
            })
            .expect("save the settings");
        controller.set_source_text("Hello");
        controller.translate(true);
        let state = controller.state();
        assert!(!state.is_translating);
        assert!(state.error_message.is_some());
    }

    #[test]
    fn clear_resets_everything() {
        let controller = AppController::new();
        controller.set_source_text("Hello");
        controller.clear_source();
        let state = controller.state();
        assert!(state.source_text.is_empty());
        assert!(state.translated_text.is_empty());
        assert!(state.detected_language.is_none());
        assert!(state.tokens_per_second.is_none());
        assert!(!state.using_fallback);
    }

    #[test]
    fn style_and_tone_persist_to_settings() {
        let controller = AppController::new();
        controller.set_style("natural");
        controller.set_tone("formal");
        let state = controller.state();
        assert_eq!(state.style, "natural");
        assert_eq!(state.tone, "formal");
        assert_eq!(state.settings.last_style, "natural");
        assert_eq!(state.settings.last_tone, "formal");
    }

    #[test]
    fn tab_switch_is_validated() {
        let controller = AppController::new();
        controller.set_tab("files");
        assert_eq!(controller.state().tab, "files");
        controller.set_tab("nonsense");
        assert_eq!(controller.state().tab, "files");
    }

    #[test]
    fn catalogue_and_provider_json_are_available() {
        assert_eq!(
            AppController::catalog_json()
                .as_array()
                .map(|items| items.len()),
            Some(28)
        );
        assert_eq!(
            providers_json().as_array().map(|items| items.len()),
            Some(9)
        );
        assert_eq!(
            translation_languages_json()
                .as_array()
                .map(|items| items.len()),
            Some(38)
        );
    }
}

#[cfg(test)]
mod translation_tests {
    use super::*;

    // The interface language belongs to the whole process, and tests run in
    // parallel: every test names its language and none switches it away from
    // English.

    #[test]
    fn the_catalogue_covers_every_interface_language() {
        let size = |language| {
            AppController::translations_in(language)
                .as_object()
                .map_or(0, |map| map.len())
        };
        let keys = size(AppLanguage::En);
        assert!(keys > 350, "expected the full catalogue, found {keys}");
        for language in ofm_i18n::available_languages() {
            assert_eq!(size(*language), keys, "{language:?} table size differs");
        }
    }

    #[test]
    fn english_translates_to_itself() {
        let label = |language| AppController::translations_in(language)["Settings"].clone();
        assert_eq!(label(AppLanguage::En), "Settings");
        assert_eq!(label(AppLanguage::Uk), "Налаштування");
    }

    #[test]
    fn login_item_strings_are_translated() {
        for key in [
            "Open at login",
            "Allow DeepL-oFM to open at login in System Settings.",
            "Could not change Open at login. %@",
        ] {
            assert_ne!(
                t_in(key, AppLanguage::Uk),
                key,
                "missing from the Ukrainian catalogue"
            );
        }
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    /// A controller whose settings, history and secrets live in a temp folder,
    /// so tests never read or write the real user profile.
    struct Fixture {
        directory: PathBuf,
        controller: AppController,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let directory = std::env::temp_dir().join(format!(
                "ofm-app-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&directory).expect("create the temp directory");
            let controller = AppController::with_directory(&directory);
            ofm_i18n::set_language(AppLanguage::En);
            Self {
                directory,
                controller,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn api_keys_round_trip_through_the_secret_store() {
        let fixture = Fixture::new("keys");
        let controller = &fixture.controller;

        let mut settings = controller.settings().clone();
        settings.provider = Provider::Groq;
        settings.base_url = Provider::Groq.base_url().to_string();
        settings.model = "llama-3.3-70b-versatile".to_string();
        settings.api_key = "  sk-secret-value  ".to_string();
        controller
            .save_settings(settings)
            .expect("save the settings");

        let stored = controller.inner.secrets.read(&Provider::Groq.key_account());
        assert_eq!(stored.trim(), "sk-secret-value");
        assert_eq!(controller.settings().api_key.trim(), "sk-secret-value");

        // A reload reads the key back from the store, not from settings.json.
        let reloaded = AppController::with_directory(&fixture.directory);
        assert_eq!(reloaded.settings().api_key.trim(), "sk-secret-value");

        let disk = std::fs::read_to_string(fixture.directory.join("settings.json"))
            .expect("settings file");
        assert!(
            !disk.contains("sk-secret-value"),
            "the key must never be written to settings.json"
        );

        // Clearing the field removes the secret.
        let mut cleared = controller.settings().clone();
        cleared.api_key = String::new();
        controller
            .save_settings(cleared)
            .expect("save the settings");
        assert!(controller
            .inner
            .secrets
            .read(&Provider::Groq.key_account())
            .trim()
            .is_empty());
    }

    #[test]
    fn switching_provider_restores_the_remembered_model() {
        let fixture = Fixture::new("providers");
        let controller = &fixture.controller;

        let mut ollama = controller.settings().clone();
        ollama.provider = Provider::Ollama;
        ollama.base_url = Provider::Ollama.base_url().to_string();
        ollama.model = "hy-mt2:7b".to_string();
        controller.save_settings(ollama).expect("save the settings");

        let mut groq = controller.settings().clone();
        groq.provider = Provider::Groq;
        groq.base_url = Provider::Groq.base_url().to_string();
        groq.model = "llama-3.3-70b-versatile".to_string();
        controller.save_settings(groq).expect("save the settings");
        assert_eq!(controller.settings().model, "llama-3.3-70b-versatile");

        // Going back must restore Ollama's own model, not keep Groq's.
        let mut back = controller.settings().clone();
        back.provider = Provider::Ollama;
        back.base_url = Provider::Ollama.base_url().to_string();
        back.model = "llama-3.3-70b-versatile".to_string();
        controller.save_settings(back).expect("save the settings");
        assert_eq!(
            controller.settings().model,
            "hy-mt2:7b",
            "the previous provider's model must not leak into Ollama"
        );
    }

    #[test]
    fn partial_settings_json_keeps_unrelated_fields() {
        let fixture = Fixture::new("partial");
        let controller = &fixture.controller;
        let before = controller.settings().clone();

        controller
            .save_settings_json(&json!({ "temperature": 1.15 }))
            .expect("save the settings");

        let after = controller.settings().clone();
        assert!((after.temperature - 1.15).abs() < 1e-3);
        assert_eq!(after.model, before.model);
        assert_eq!(after.provider, before.provider);
        assert_eq!(after.interface_language, before.interface_language);
    }

    /// The catalogue applies the provider before the form repaints; the key
    /// text still belongs to the old provider and must not follow it.
    #[test]
    fn a_stale_key_cannot_land_under_the_new_provider() {
        let fixture = Fixture::new("stale-key");
        let controller = &fixture.controller;

        let mut openrouter = controller.settings().clone();
        openrouter.provider = Provider::OpenRouter;
        openrouter.base_url = "http://127.0.0.1:1".to_string();
        openrouter.model = "meta-llama/llama-3.3-70b-instruct:free".to_string();
        openrouter.api_key = "sk-or-v1-openrouter-key".to_string();
        controller
            .save_settings(openrouter)
            .expect("save the settings");

        // Exactly the dialog state after picking a Groq model in the catalogue:
        // the provider is Groq while the key text is still OpenRouter's.
        let mut stale = controller.settings().clone();
        stale.provider = Provider::Groq;
        stale.base_url = "http://127.0.0.1:1".to_string();
        stale.model = "llama-3.3-70b-versatile".to_string();
        stale.api_key = "sk-or-v1-openrouter-key".to_string();
        controller.save_settings(stale).expect("save the settings");

        assert!(
            controller
                .inner
                .secrets
                .read(&Provider::Groq.key_account())
                .trim()
                .is_empty(),
            "an OpenRouter key must never be stored under provider:groq"
        );
        assert_eq!(
            controller
                .inner
                .secrets
                .read(&Provider::OpenRouter.key_account())
                .trim(),
            "sk-or-v1-openrouter-key",
            "the key must stay with the provider it belongs to"
        );
        assert!(
            controller.settings().api_key.trim().is_empty(),
            "the live settings must show Groq's own (empty) key"
        );
    }

    /// The fallback key follows the same rule as the primary one.
    #[test]
    fn a_stale_fallback_key_cannot_land_under_the_new_fallback_provider() {
        let fixture = Fixture::new("stale-fallback-key");
        let controller = &fixture.controller;

        let mut first = controller.settings().clone();
        first.provider = Provider::Ollama;
        first.base_url = "http://127.0.0.1:1".to_string();
        first.model = "hy-mt2:7b".to_string();
        first.fallback_enabled = true;
        first.fallback_provider = Provider::OpenRouter;
        first.fallback_base_url = "http://127.0.0.1:1".to_string();
        first.fallback_model = "meta-llama/llama-3.3-70b-instruct:free".to_string();
        first.fallback_api_key = "sk-or-fallback-key".to_string();
        controller.save_settings(first).expect("save the settings");

        // The fallback provider changes while the form still shows the
        // OpenRouter fallback key.
        let mut stale = controller.settings().clone();
        stale.fallback_provider = Provider::Groq;
        stale.fallback_base_url = "http://127.0.0.1:1".to_string();
        stale.fallback_model = "llama-3.3-70b-versatile".to_string();
        stale.fallback_api_key = "sk-or-fallback-key".to_string();
        controller.save_settings(stale).expect("save the settings");

        assert!(
            controller
                .inner
                .secrets
                .read(&Provider::Groq.key_account())
                .trim()
                .is_empty(),
            "an OpenRouter fallback key must never be stored under provider:groq"
        );
        assert_eq!(
            controller
                .inner
                .secrets
                .read(&Provider::OpenRouter.key_account())
                .trim(),
            "sk-or-fallback-key"
        );
    }

    /// A shared primary/fallback account is written once, and an empty
    /// fallback field cannot delete the primary key.
    #[test]
    fn a_shared_fallback_account_keeps_the_primary_key() {
        let fixture = Fixture::new("shared-key");
        let controller = &fixture.controller;

        let mut settings = controller.settings().clone();
        settings.provider = Provider::Groq;
        settings.base_url = "http://127.0.0.1:1".to_string();
        settings.model = "llama-3.3-70b-versatile".to_string();
        settings.fallback_enabled = true;
        settings.fallback_provider = Provider::Groq;
        settings.fallback_base_url = "http://127.0.0.1:1".to_string();
        settings.fallback_model = "llama-3.3-70b-versatile".to_string();
        settings.api_key = "gsk-primary-key".to_string();
        settings.fallback_api_key = String::new();
        controller
            .save_settings(settings)
            .expect("save the settings");

        assert_eq!(
            controller
                .inner
                .secrets
                .read(&Provider::Groq.key_account())
                .trim(),
            "gsk-primary-key",
            "the empty fallback field must not delete the primary key"
        );

        let reloaded = AppController::with_directory(&fixture.directory);
        assert_eq!(reloaded.settings().api_key.trim(), "gsk-primary-key");
        assert_eq!(
            reloaded.settings().fallback_api_key.trim(),
            "gsk-primary-key"
        );
    }
}

#[cfg(test)]
mod concurrency_tests {
    use super::*;

    struct Fixture {
        directory: PathBuf,
        controller: AppController,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let directory = std::env::temp_dir().join(format!(
                "ofm-concurrency-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&directory).expect("create the temp directory");
            let controller = AppController::with_directory(&directory);
            ofm_i18n::set_language(AppLanguage::En);
            Self {
                directory,
                controller,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    /// Run `body` on a worker thread and fail instead of hanging forever.
    ///
    /// Every method reaches for the `state` and `settings` locks, so a lock-order
    /// regression shows up here as a timeout rather than as a wedged app.
    fn within<T: Send + 'static>(seconds: u64, body: impl FnOnce() -> T + Send + 'static) -> T {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let value = body();
            let _ = sender.send(value);
        });
        receiver
            .recv_timeout(Duration::from_secs(seconds))
            .expect("the controller deadlocked")
    }

    #[test]
    fn speak_does_not_re_enter_the_state_lock() {
        let fixture = Fixture::new("speak");
        fixture.controller.set_source_text("Hello");
        let controller = fixture.controller.clone();
        // `speak` reads the state to pick the text and the language; taking the
        // same read lock twice used to deadlock here.
        within(5, move || controller.speak("source"));
        within(5, move || {
            let controller = fixture.controller.clone();
            controller.speak("translation");
        });
    }

    #[test]
    fn concurrent_commands_do_not_deadlock() {
        let fixture = Fixture::new("parallel");
        let controller = fixture.controller.clone();
        // Kept small on purpose: every step writes settings to disk, so a loaded
        // CI box can take seconds. The deadline is what catches a real lock-order
        // deadlock, not the amount of work.
        const STEPS: usize = 12;
        const WORKERS: usize = 4;
        const DEADLOCK_TIMEOUT: Duration = Duration::from_secs(60);
        let mut workers = Vec::with_capacity(WORKERS);
        for index in 0..WORKERS {
            let controller = controller.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for step in 0..STEPS {
                    controller.set_source_text(&format!("text {index}-{step}"));
                    controller.set_style(if step % 2 == 0 { "natural" } else { "auto" });
                    controller.set_tone(if step % 3 == 0 { "formal" } else { "standard" });
                    controller.set_source_language(if step % 2 == 0 { "auto" } else { "en" });
                    controller.set_target_language(if step % 2 == 0 { "uk" } else { "de" });
                    let _ = controller.state();
                    controller.clear_source();
                }
                let _ = sender.send(());
            });
            workers.push(receiver);
        }

        let deadline = Instant::now() + DEADLOCK_TIMEOUT;
        for (index, receiver) in workers.into_iter().enumerate() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining) {
                Ok(()) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!(
                    "timed out after {DEADLOCK_TIMEOUT:?} waiting for concurrent worker \
                     {index}: the controller deadlocked (a timeout, not an assertion failure)"
                ),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("concurrent worker {index} panicked")
                }
            }
        }
    }

    #[test]
    fn style_changes_reach_the_injected_settings_file() {
        let fixture = Fixture::new("settings-path");
        fixture.controller.set_style("natural");
        fixture.controller.set_tone("formal");
        let disk = std::fs::read_to_string(fixture.directory.join("settings.json"))
            .expect("settings file");
        assert!(disk.contains("natural"), "style not persisted: {disk}");
        assert!(disk.contains("formal"), "tone not persisted: {disk}");
    }

    #[test]
    fn an_empty_pane_is_not_served_from_the_cache() {
        let fixture = Fixture::new("cache");
        let controller = &fixture.controller;
        let mut settings = controller.settings().clone();
        settings.model = "hy-mt2:7b".to_string();
        settings.auto_translate = false;
        // Port 1 is closed, so the job fails immediately; the point is that it
        // *starts* instead of being swallowed by the cache.
        settings.base_url = "http://127.0.0.1:1".to_string();
        controller
            .save_settings(settings)
            .expect("save the settings");

        controller.set_source_text("Hello");
        controller.translate(true);
        let first = controller.state_guard();
        let started = first.is_translating;
        drop(first);
        assert!(started, "the first request must start");

        controller.cancel();
        controller.clear_source();
        controller.set_source_text("Hello");
        controller.translate(false);
        let second = controller.state_guard();
        assert!(
            second.is_translating,
            "a cleared pane must not be served from the cache"
        );
    }

    /// A start and a cancel racing must not wedge: both take the outer
    /// `translate_lock`, and neither holds the job lock while taking `state`.
    #[test]
    fn cancelling_while_a_translation_starts_does_not_deadlock() {
        let fixture = Fixture::new("cancel-start");
        let controller = fixture.controller.clone();
        let mut settings = controller.settings().clone();
        settings.model = "hy-mt2:7b".to_string();
        settings.auto_translate = false;
        settings.base_url = "http://127.0.0.1:1".to_string();
        controller
            .save_settings(settings)
            .expect("save the settings");
        controller.set_source_text("Hello");

        let (done_sender, done) = std::sync::mpsc::channel();
        let starter = controller.clone();
        let starter_done = done_sender.clone();
        std::thread::spawn(move || {
            for round in 0..40 {
                starter.set_source_text(&format!("Round {round}"));
                starter.translate(true);
            }
            let _ = starter_done.send(());
        });
        let canceller = controller.clone();
        std::thread::spawn(move || {
            for _ in 0..40 {
                canceller.cancel();
            }
            let _ = done_sender.send(());
        });

        for index in 0..2 {
            done.recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|_| {
                    panic!(
                        "worker {index} timed out: cancelling while a translation starts \
                     deadlocked"
                    )
                });
        }
        controller.cancel();
        controller.clear_source();
    }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod login_item_tests {
    use super::*;

    /// A controller whose profile and login-item home live in a temp folder,
    /// so the real user profile is never read or written.
    struct Fixture {
        directory: PathBuf,
        controller: AppController,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let directory = std::env::temp_dir().join(format!(
                "ofm-app-login-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or(0)
            ));
            let profile = directory.join("profile");
            let login_home = directory.join("home");
            std::fs::create_dir_all(&profile).expect("create the profile");
            std::fs::create_dir_all(&login_home).expect("create the login home");
            let controller = AppController::build(
                Some(profile),
                StartupLocation::with_root(login_home),
                Box::new(tests_support::FakeDesktop::default()),
            );
            Self {
                directory,
                controller,
            }
        }

        fn entry(&self) -> PathBuf {
            self.directory
                .join("home")
                .join(".config")
                .join("autostart")
                .join("deepl-ofm.desktop")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn construction_reads_the_platform_status() {
        let fixture = Fixture::new("status");
        let state = fixture.controller.state();
        assert_eq!(state.login_item_status, "disabled");
        assert!(state.login_item_error.is_none());
    }

    #[test]
    fn enabling_and_disabling_update_the_state() {
        let fixture = Fixture::new("toggle");

        fixture.controller.set_login_item(true);
        let state = fixture.controller.state();
        assert_eq!(state.login_item_status, "enabled");
        assert!(state.login_item_error.is_none());
        assert!(fixture.entry().is_file());

        fixture.controller.set_login_item(false);
        let state = fixture.controller.state();
        assert_eq!(state.login_item_status, "disabled");
        assert!(!fixture.entry().exists());
    }

    #[test]
    fn reading_external_login_changes_also_refreshes_the_snapshot() {
        let fixture = Fixture::new("external-change");
        fixture.controller.set_login_item(true);
        std::fs::remove_file(fixture.entry()).expect("disable startup externally");

        assert_eq!(
            fixture.controller.login_item_status(),
            StartupStatus::Disabled
        );
        assert_eq!(fixture.controller.state().login_item_status, "disabled");
    }

    #[test]
    fn changes_emit_a_login_item_event() {
        let fixture = Fixture::new("event");
        let mut events = fixture.controller.subscribe();

        fixture.controller.set_login_item(true);

        let mut emitted = None;
        while let Ok(event) = events.try_recv() {
            if let AppEvent::LoginItem { value } = event {
                emitted = Some(value);
            }
        }
        assert_eq!(emitted.as_deref(), Some("enabled"));
    }

    #[test]
    fn a_platform_failure_is_kept_as_an_error() {
        let fixture = Fixture::new("failure");
        std::fs::write(fixture.directory.join("home").join(".config"), b"blocked")
            .expect("block the autostart parent");

        fixture.controller.set_login_item(true);
        let state = fixture.controller.state();
        assert_eq!(state.login_item_status, "disabled");
        assert!(
            state.login_item_error.is_some(),
            "the platform failure must be shown to the user"
        );
    }
}

/// A loopback OpenAI-compatible server for tests that need a real streaming
/// response: no extra crates, plain `std::net` and hand-written HTTP/1.1.
#[cfg(test)]
mod fake_backend {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// Pause between the two streamed chunks, long enough that the partial
    /// callback runs before the final result.
    const CHUNK_GAP: Duration = Duration::from_millis(200);

    /// A running fake backend; the accept thread stops when this is dropped.
    pub struct FakeBackend {
        base_url: String,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeBackend {
        /// Start a server that answers every chat request with `translation`.
        pub fn start(translation: &str) -> Self {
            let translation = translation.to_string();
            Self::start_with(move |_| Some(translation.clone()))
        }

        /// Start a server that looks at the request; `None` is a failure.
        pub fn start_with(answer: impl Fn(&str) -> Option<String> + Send + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind the fake backend");
            listener
                .set_nonblocking(true)
                .expect("make the fake backend non-blocking");
            let address = listener.local_addr().expect("fake backend address");
            let requests: Arc<Mutex<Vec<String>>> = Arc::default();
            let stop = Arc::new(AtomicBool::new(false));
            let thread_requests = Arc::clone(&requests);
            let thread_stop = Arc::clone(&stop);
            let handle = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => serve(stream, &answer, &thread_requests),
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base_url: format!("http://{address}/v1"),
                requests,
                stop,
                handle: Some(handle),
            }
        }

        /// Base URL to put into the provider settings.
        pub fn base_url(&self) -> &str {
            &self.base_url
        }

        /// Every request body received so far.
        pub fn requests(&self) -> Vec<String> {
            self.requests
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone()
        }

        /// Wait for the first chat request (the `/models` probe has no body).
        pub fn wait_for_translation_requests(&self, timeout: Duration) -> Vec<String> {
            let deadline = Instant::now() + timeout;
            loop {
                let requests: Vec<String> = self
                    .requests()
                    .into_iter()
                    .filter(|body| body.contains("\"messages\""))
                    .collect();
                if !requests.is_empty() {
                    return requests;
                }
                assert!(
                    Instant::now() <= deadline,
                    "the fake backend received no translation request within {timeout:?}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    impl Drop for FakeBackend {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn serve(
        mut stream: TcpStream,
        answer: &impl Fn(&str) -> Option<String>,
        requests: &Mutex<Vec<String>>,
    ) {
        // macOS hands the listener's non-blocking mode on to the connection.
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let Ok(clone) = stream.try_clone() else {
            return;
        };
        let mut reader = BufReader::new(clone);
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        requests
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(String::from_utf8_lossy(&body).into_owned());

        let Some(translation) = answer(&String::from_utf8_lossy(&body)) else {
            let _ = stream.write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        };
        let frames = sse_frames(&translation);
        let total: usize = frames.iter().map(Vec::len).sum();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
        );
        if stream.write_all(head.as_bytes()).is_err() {
            return;
        }
        for (index, frame) in frames.iter().enumerate() {
            // An unusable short answer is asked for many times over.
            if index > 0 && translation.len() > 3 {
                std::thread::sleep(CHUNK_GAP);
            }
            if stream.write_all(frame).is_err() {
                return;
            }
            let _ = stream.flush();
        }
    }

    fn sse_frame(content: &str) -> Vec<u8> {
        let value = serde_json::json!({
            "choices": [{"delta": {"content": content}, "finish_reason": null}],
        });
        format!("data: {value}\n\n").into_bytes()
    }

    /// Two content frames and the terminal frames, as separate writes.
    fn sse_frames(translation: &str) -> Vec<Vec<u8>> {
        let split = translation
            .char_indices()
            .map(|(index, _)| index)
            .take_while(|index| *index < translation.len() / 2)
            .last()
            .unwrap_or(0);
        let (first, second) = translation.split_at(split);
        let done = serde_json::json!({"choices": [{"delta": {}, "finish_reason": "stop"}]});
        vec![
            sse_frame(first),
            sse_frame(second),
            format!("data: {done}\n\ndata: [DONE]\n\n").into_bytes(),
        ]
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    struct Fixture {
        directory: PathBuf,
        controller: AppController,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let directory = std::env::temp_dir().join(format!(
                "ofm-files-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&directory).expect("create the temp directory");
            let controller = AppController::with_directory(&directory);
            ofm_i18n::set_language(AppLanguage::En);
            Self {
                directory,
                controller,
            }
        }

        fn use_backend(&self, backend: &fake_backend::FakeBackend, model: &str) {
            let mut settings = self.controller.settings().clone();
            settings.provider = Provider::Custom;
            settings.base_url = backend.base_url().to_string();
            settings.model = model.to_string();
            settings.auto_translate = false;
            settings.keep_history = true;
            self.controller
                .save_settings(settings)
                .expect("save the settings");
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    fn stage_job(controller: &AppController, staged: &Path, name: &str) {
        let job = FileJob {
            state: FileJobState::Done.value().to_string(),
            output: Some(staged.to_string_lossy().into_owned()),
            result_name: Some(name.to_string()),
            ..FileJob::default()
        };
        {
            let mut state = controller
                .inner
                .state
                .write()
                .unwrap_or_else(|poison| poison.into_inner());
            state.file_job = Some(job);
        }
    }

    /// A language change is not typing: it starts at once, not after the delay.
    #[test]
    fn a_language_change_starts_without_waiting_for_the_debounce() {
        let backend = fake_backend::FakeBackend::start("Hallo Welt.");
        let fixture = Fixture::new("language-immediate");
        let mut settings = fixture.controller.settings().clone();
        settings.provider = Provider::Custom;
        settings.base_url = backend.base_url().to_string();
        settings.model = "test-model".to_string();
        settings.auto_translate = true;
        settings.debounce = 2.0;
        fixture
            .controller
            .save_settings(settings)
            .expect("save the settings");
        let controller = &fixture.controller;

        controller.set_source_text("Hello world.");
        assert!(
            !controller.state().is_translating,
            "typing must still wait for the debounce"
        );
        controller.set_target_language("de");
        assert!(
            controller.state().is_translating,
            "an explicit language change must start translating at once"
        );
        let requests = backend.wait_for_translation_requests(Duration::from_secs(5));
        assert!(
            !requests.is_empty(),
            "the new language pair must reach the engine"
        );
        controller.cancel();
        controller.clear_source();
    }

    #[test]
    fn changing_language_discards_the_previous_streamed_text_immediately() {
        let backend = fake_backend::FakeBackend::start("Guten Morgen.");
        let fixture = Fixture::new("switch-partial");
        fixture.use_backend(&backend, "test-model");
        let controller = &fixture.controller;
        controller.set_target_language("de");
        controller.set_source_text("Good morning.\n\nCan you send me the report?");
        controller.translate(true);

        let deadline = Instant::now() + Duration::from_secs(5);
        while controller.translated_text().is_empty() {
            assert!(Instant::now() < deadline, "no German preview arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(controller.state().is_translating);
        controller.set_target_language("fr");
        let state = controller.state();
        assert!(state.is_translating);
        assert!(state.translated_text.is_empty());
        controller.cancel();
    }

    /// A Ukrainian document must not inherit the English text pane's detection.
    #[test]
    fn a_document_is_translated_from_its_own_language() {
        let backend = fake_backend::FakeBackend::start(
            "Hallo, dies ist ein ukrainisches Dokument über Übersetzung.",
        );
        let fixture = Fixture::new("document-language");
        // TranslateGemma's published instruction names the source language, so
        // the request body shows exactly which language the document picked.
        fixture.use_backend(&backend, "translategemma:4b");
        let controller = &fixture.controller;

        controller.set_source_text(
            "Hello, this is an English document about translation. It contains several sentences.",
        );
        assert_eq!(
            controller.state().detected_language.as_deref(),
            Some("en"),
            "the text pane must hold English for the regression to mean anything"
        );

        let path = fixture.directory.join("report.txt");
        std::fs::write(
            &path,
            "Привіт, це український документ про переклад. Він містить кілька речень і слів.",
        )
        .expect("write the Ukrainian document");
        controller.start_file_translation(&path, Some("de"));

        let requests = backend.wait_for_translation_requests(Duration::from_secs(10));
        let joined = requests.join("\n");
        assert!(
            joined.contains("Ukrainian (uk) to German (de)"),
            "the document's own language must reach the engine: {joined}"
        );
        assert!(
            !joined.contains("English (en) to German"),
            "the Translate pane's detection must not leak into the document: {joined}"
        );

        controller.cancel_file_translation();
        controller.clear_file_job();
    }

    /// A streaming translation repaints the pane before the job finishes, but
    /// history and metrics only ever see the final output.
    #[test]
    fn streaming_partials_reach_the_pane_without_becoming_the_result() {
        let backend = fake_backend::FakeBackend::start("Hallo Welt.\n\nZweiter Absatz.");
        let fixture = Fixture::new("streaming");
        fixture.use_backend(&backend, "test-model");
        let controller = &fixture.controller;
        let mut events = controller.subscribe();

        controller.set_source_text("Hello world.\n\nSecond paragraph.");
        controller.set_source_language("auto");
        controller.set_target_language("de");
        controller.translate(true);

        let mut partials: Vec<String> = Vec::new();
        let mut final_text = String::new();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() <= deadline {
            match events.try_recv() {
                Ok(AppEvent::TranslationPartial { value }) => partials.push(value),
                Ok(AppEvent::TranslatedText { value }) => {
                    final_text = value;
                    break;
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }

        assert!(!partials.is_empty(), "the pane never saw a partial result");
        assert!(!final_text.is_empty(), "the job did not finish in time");
        assert!(
            partials.iter().all(|partial| !partial.is_empty()),
            "empty partials must not repaint the pane: {partials:?}"
        );
        assert!(
            partials
                .iter()
                .all(|partial| !partial.is_empty() && final_text.starts_with(partial.trim_end())),
            "a partial must be a prefix of the final text: {partials:?} vs {final_text:?}"
        );

        // History is written after the result and carries the final text only.
        let deadline = Instant::now() + Duration::from_secs(5);
        while controller.history_search("").is_empty() && Instant::now() <= deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(controller.state().translated_text, final_text);
        let history = controller.history_search("");
        assert!(
            !history.is_empty(),
            "the finished job must be written to history"
        );
        assert_eq!(history[0].translated_text, final_text);
    }

    /// Saving twice copies the staged working copy, never the previous save.
    #[test]
    fn repeated_saves_copy_the_staged_file() {
        let fixture = Fixture::new("repeat-save");
        let staging = fixture.directory.join("staging");
        std::fs::create_dir_all(&staging).expect("create the staging folder");
        let staged = staging.join("report_uk.pdf");
        std::fs::write(&staged, b"translated document").expect("write the staged file");
        stage_job(&fixture.controller, &staged, "report_uk.pdf");

        let first = fixture.directory.join("first.pdf");
        fixture.controller.save_translated_file(&first);
        assert_eq!(
            std::fs::read(&first).expect("first save"),
            b"translated document"
        );

        // The user edits the saved copy; the staged file is untouched.
        std::fs::write(&first, b"edited by the user").expect("edit the saved copy");
        let second = fixture.directory.join("second.pdf");
        fixture.controller.save_translated_file(&second);
        assert_eq!(
            std::fs::read(&second).expect("second save"),
            b"translated document",
            "the second save must copy the staged file, not the first destination"
        );

        let job = fixture.controller.state().file_job.expect("job");
        assert_eq!(
            job.output.as_deref(),
            Some(staged.to_string_lossy().as_ref()),
            "the staged source must stay the job output"
        );
        assert_eq!(
            job.saved_path.as_deref(),
            Some(second.to_string_lossy().as_ref())
        );
        assert_eq!(job.save_error, None);
    }

    /// The temporary file is unique, so a neighbouring `.part` file survives.
    #[test]
    fn saving_does_not_clobber_a_neighbouring_part_file() {
        let fixture = Fixture::new("part-neighbour");
        let staging = fixture.directory.join("staging");
        std::fs::create_dir_all(&staging).expect("create the staging folder");
        let staged = staging.join("report_uk.pdf");
        std::fs::write(&staged, b"translated document").expect("write the staged file");
        stage_job(&fixture.controller, &staged, "report_uk.pdf");

        let destination = fixture.directory.join("report.pdf");
        let neighbour = fixture.directory.join("report.pdf.part");
        std::fs::write(&neighbour, b"the user's own file").expect("write the neighbour");

        fixture.controller.save_translated_file(&destination);

        assert_eq!(
            std::fs::read(&neighbour).expect("neighbour still exists"),
            b"the user's own file",
            "report.pdf must not write through report.pdf.part"
        );
        assert_eq!(
            std::fs::read(&destination).expect("destination"),
            b"translated document"
        );
    }

    /// A failed rename removes its unique temporary file.
    #[test]
    fn a_failed_save_leaves_no_temporary_file() {
        let fixture = Fixture::new("failed-save");
        let staging = fixture.directory.join("staging");
        std::fs::create_dir_all(&staging).expect("create the staging folder");
        let staged = staging.join("report_uk.pdf");
        std::fs::write(&staged, b"translated document").expect("write the staged file");
        stage_job(&fixture.controller, &staged, "report_uk.pdf");

        // A directory cannot be replaced by a file, so the rename fails.
        let destination = fixture.directory.join("blocked");
        std::fs::create_dir_all(&destination).expect("create the blocking directory");
        fixture.controller.save_translated_file(&destination);
        assert!(
            fixture
                .controller
                .state()
                .file_job
                .expect("job")
                .save_error
                .is_some(),
            "the failure must be reported"
        );

        let leftovers: Vec<_> = std::fs::read_dir(&fixture.directory)
            .expect("read the destination folder")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".part"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary files leaked: {leftovers:?}"
        );
    }

    /// `clear_file_job` and controller shutdown both delete the staging folder.
    #[test]
    fn staging_is_cleaned_up_on_clear_and_on_shutdown() {
        let fixture = Fixture::new("staging-cleanup");
        let staging = fixture.directory.join("clear-staging");
        std::fs::create_dir_all(&staging).expect("create the staging folder");
        let staged = staging.join("report_uk.pdf");
        std::fs::write(&staged, b"translated document").expect("write the staged file");
        stage_job(&fixture.controller, &staged, "report_uk.pdf");
        *fixture
            .controller
            .inner
            .file_staging
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(staging.clone());
        fixture.controller.clear_file_job();
        assert!(
            !staging.exists(),
            "clear_file_job must delete the staging folder"
        );

        let directory = fixture.directory.join("shutdown");
        std::fs::create_dir_all(&directory).expect("create a directory");
        let shutdown_staging = directory.join("document");
        std::fs::create_dir_all(&shutdown_staging).expect("create the shutdown staging folder");
        {
            let controller = AppController::with_directory(&directory);
            *controller
                .inner
                .file_staging
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(shutdown_staging.clone());
        }
        assert!(
            !shutdown_staging.exists(),
            "dropping the controller must delete the staging folder"
        );
    }

    /// The next `FileJob` event, or a panic when none arrives.
    fn next_file_job(
        events: &mut tokio::sync::broadcast::Receiver<AppEvent>,
    ) -> Option<Box<FileJob>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match events.try_recv() {
                Ok(AppEvent::FileJob { value }) => return value,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "no FileJob event arrived");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("the event stream ended: {error}"),
            }
        }
    }

    /// Clearing a finished job must emit `null`, not an empty `FileJob` object:
    /// the frontend treats any object as a job and hides the drop zone with no
    /// card to replace it.
    #[test]
    fn clearing_a_finished_job_emits_null_and_empties_the_snapshot() {
        let fixture = Fixture::new("clear-event");
        let staging = fixture.directory.join("staging");
        std::fs::create_dir_all(&staging).expect("create the staging folder");
        let staged = staging.join("report_uk.pdf");
        std::fs::write(&staged, b"translated document").expect("write the staged file");
        stage_job(&fixture.controller, &staged, "report_uk.pdf");

        let before = serde_json::to_value(fixture.controller.state()).expect("serialise");
        assert!(
            before["fileJob"].is_object(),
            "the finished job must be in the snapshot: {before}"
        );

        let mut events = fixture.controller.subscribe();
        fixture.controller.clear_file_job();

        assert!(
            fixture.controller.state().file_job.is_none(),
            "the in-memory job must be cleared"
        );
        assert!(
            next_file_job(&mut events).is_none(),
            "clearing must emit `null`, not an empty job"
        );
        let after = serde_json::to_value(fixture.controller.state()).expect("serialise");
        assert!(
            after["fileJob"].is_null(),
            "the snapshot must carry a null job: {after}"
        );
    }

    /// Clearing a running job cancels its worker and deletes its staging, so it
    /// cannot publish a ghost job after the drop zone is back.
    #[test]
    fn clearing_a_running_job_cancels_it_and_leaves_no_ghost() {
        let fixture = Fixture::new("clear-running");
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
        *fixture
            .controller
            .inner
            .file_cancel
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(Arc::clone(&cancel));
        {
            let mut state = fixture
                .controller
                .inner
                .state
                .write()
                .unwrap_or_else(|poison| poison.into_inner());
            state.file_job = Some(FileJob {
                path: "report.pdf".to_string(),
                state: FileJobState::Reading.value().to_string(),
                ..FileJob::default()
            });
        }
        let staging = fixture.directory.join("running-staging");
        std::fs::create_dir_all(&staging).expect("create the staging folder");
        *fixture
            .controller
            .inner
            .file_staging
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(staging.clone());

        let mut events = fixture.controller.subscribe();
        fixture.controller.clear_file_job();

        assert!(
            cancel.load(Ordering::SeqCst),
            "the running worker must be cancelled"
        );
        assert!(fixture.controller.state().file_job.is_none());
        assert!(
            !staging.exists(),
            "the staged output must be deleted on clear"
        );
        assert!(next_file_job(&mut events).is_none());
    }

    /// A failed job must not block the next document: the retry path replaces
    /// the card instead of leaving the Files tab stuck on the error.
    #[test]
    fn a_failed_job_is_replaced_by_the_next_document() {
        let backend = fake_backend::FakeBackend::start("Hallo.");
        let fixture = Fixture::new("replace-failed");
        fixture.use_backend(&backend, "test-model");
        {
            let mut state = fixture
                .controller
                .inner
                .state
                .write()
                .unwrap_or_else(|poison| poison.into_inner());
            state.file_job = Some(FileJob {
                path: "old.pdf".to_string(),
                state: FileJobState::Failed.value().to_string(),
                message: Some("No selectable text found.".to_string()),
                ..FileJob::default()
            });
        }

        let path = fixture.directory.join("second.txt");
        std::fs::write(&path, "Hello.").expect("write the second document");
        fixture.controller.start_file_translation(&path, Some("de"));

        let job = fixture.controller.state().file_job.expect("a new job");
        assert_eq!(
            job.path,
            path.to_string_lossy(),
            "the failed job must be replaced by the new document"
        );
        assert_ne!(
            job.state,
            FileJobState::Failed.value(),
            "the new job must not inherit the failure"
        );
        fixture.controller.cancel_file_translation();
        fixture.controller.clear_file_job();
    }
}

/// Regressions found by the December 2026 audit.
#[cfg(test)]
mod audit_tests {
    use super::fake_backend::FakeBackend;
    use super::*;

    struct Fixture {
        directory: PathBuf,
        desktop: tests_support::FakeDesktop,
        controller: AppController,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let directory = std::env::temp_dir().join(format!(
                "ofm-audit-{tag}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&directory).expect("create the profile");
            Self::open(directory)
        }

        fn open(directory: PathBuf) -> Self {
            let desktop = tests_support::FakeDesktop::default();
            let controller = AppController::build(
                Some(directory.clone()),
                StartupLocation::with_root(&directory),
                Box::new(desktop.clone()),
            );
            ofm_i18n::set_language(AppLanguage::En);
            Self {
                directory,
                desktop,
                controller,
            }
        }

        fn configure(&self, base_url: &str, change: impl FnOnce(&mut AppSettings)) {
            let mut settings = self.controller.settings().clone();
            settings.provider = Provider::Custom;
            settings.base_url = base_url.to_string();
            settings.model = "test-model".to_string();
            settings.auto_translate = false;
            settings.translate_in_one_request = false;
            settings.last_target_code = "en".to_string();
            change(&mut settings);
            self.controller.save_settings(settings).expect("settings");
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[track_caller]
    fn wait(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    const NOWHERE: &str = "http://127.0.0.1:1";
    const TWO_PARAGRAPHS: &str = "Erster Absatz.\n\nZweiter Absatz.";

    /// Answers the first paragraph; `second` decides about the other one.
    fn first_paragraph_only(second: impl Fn() -> Option<String> + Send + 'static) -> FakeBackend {
        FakeBackend::start_with(move |body| {
            if body.contains("Erster") {
                Some("First paragraph.".to_string())
            } else {
                second()
            }
        })
    }

    #[test]
    fn a_failed_copy_is_reported() {
        let fixture = Fixture::new("copy");
        let controller = &fixture.controller;
        controller.set_source_text("Hello");
        let mut events = controller.subscribe();
        fixture.desktop.locked.store(true, Ordering::SeqCst);

        let error = controller
            .copy_source()
            .expect_err("the clipboard is taken");
        assert!(error.contains("clipboard"), "{error}");
        assert!(controller.copy_text("x").is_err());
        assert!(events.try_recv().is_err(), "nothing may claim success");

        fixture.desktop.locked.store(false, Ordering::SeqCst);
        controller.copy_source().expect("copied");
        assert_eq!(controller.clipboard().as_deref(), Some("Hello"));
        assert!(matches!(
            events.try_recv(),
            Ok(AppEvent::CopyFeedback { .. })
        ));
    }

    #[test]
    fn two_failing_providers_never_present_the_source_as_a_translation() {
        let fixture = Fixture::new("both-fail");
        fixture.configure(NOWHERE, |settings| {
            settings.fallback_enabled = true;
            settings.fallback_provider = Provider::LmStudio;
            settings.fallback_base_url = "http://127.0.0.1:2".to_string();
            settings.fallback_model = "backup".to_string();
        });
        let controller = &fixture.controller;
        controller.set_source_text("Guten Morgen.");
        controller.translate(true);
        wait("the failure", || !controller.state().is_translating);

        let state = controller.state();
        assert_eq!(state.translated_text, "");
        assert!(!state.incomplete);
        assert!(state.error_message.is_some());
        assert_eq!(state.backend_status, "failed");
        assert!(controller.history_search("").is_empty());
    }

    #[test]
    fn a_failure_keeps_the_finished_paragraphs() {
        let backend = first_paragraph_only(|| None);
        let fixture = Fixture::new("keep-on-error");
        fixture.configure(backend.base_url(), |_| {});
        let controller = &fixture.controller;
        controller.set_source_text(TWO_PARAGRAPHS);
        controller.translate(true);
        wait("the failure", || !controller.state().is_translating);

        let state = controller.state();
        assert_eq!(state.translated_text, "First paragraph.");
        assert!(state.incomplete);
        assert!(state.error_message.is_some());
        assert!(controller.history_search("").is_empty());

        // The next run starts clean.
        controller.translate(true);
        assert!(!controller.state().incomplete);
        controller.cancel();
    }

    #[test]
    fn stop_keeps_the_finished_text_and_swap_keeps_the_original() {
        let backend = first_paragraph_only(|| {
            std::thread::sleep(Duration::from_millis(500));
            Some("Second paragraph.".to_string())
        });
        let fixture = Fixture::new("stop");
        fixture.configure(backend.base_url(), |_| {});
        let controller = &fixture.controller;
        controller.set_source_language("de");
        controller.set_source_text(TWO_PARAGRAPHS);
        controller.translate(true);
        wait("the first paragraph", || {
            !controller.translated_text().is_empty()
        });

        // Swapping now would make half a translation the new source.
        controller.swap_languages();
        assert_eq!(controller.source_text(), TWO_PARAGRAPHS);
        assert_eq!(controller.state().source_language, "en");
        controller.swap_languages();
        assert_eq!(controller.source_text(), TWO_PARAGRAPHS);
        wait("the first paragraph again", || {
            controller.translated_text() == "First paragraph."
        });

        controller.cancel();
        let state = controller.state();
        assert_eq!(state.translated_text, "First paragraph.");
        assert!(!state.is_translating);
        assert!(state.incomplete);
        assert!(state.error_message.is_none());
        controller.swap_languages();
        assert_eq!(controller.source_text(), TWO_PARAGRAPHS);
        controller.cancel();
    }

    #[test]
    fn swapping_a_finished_translation_exchanges_the_texts() {
        let backend = FakeBackend::start("Good morning.");
        let fixture = Fixture::new("swap");
        fixture.configure(backend.base_url(), |_| {});
        let controller = &fixture.controller;
        controller.set_source_language("de");
        controller.set_source_text("Guten Morgen.");
        controller.translate(true);
        wait("the translation", || !controller.state().is_translating);
        controller.swap_languages();
        assert_eq!(controller.source_text(), "Good morning.");
        controller.cancel();
    }

    /// Start `TWO_PARAGRAPHS` as a file and return its controller fixture.
    fn translate_file(tag: &str, backend: &FakeBackend) -> Fixture {
        let fixture = Fixture::new(tag);
        fixture.configure(backend.base_url(), |_| {});
        let path = fixture.directory.join("report.txt");
        std::fs::write(&path, TWO_PARAGRAPHS).expect("write the document");
        fixture.controller.start_file_translation(&path, Some("en"));
        fixture
    }

    fn assert_saves_the_finished_part(fixture: &Fixture) {
        let job = fixture.controller.state().file_job.expect("job");
        assert!(job.incomplete);
        assert_eq!(job.result_name.as_deref(), Some("report_en_incomplete.txt"));
        assert_eq!(job.warnings, 1);
        let destination = fixture.directory.join("saved.txt");
        fixture.controller.save_translated_file(&destination);
        assert_eq!(
            std::fs::read_to_string(destination).expect("saved"),
            "First paragraph.\n\nZweiter Absatz."
        );
    }

    #[test]
    fn a_failed_file_keeps_the_finished_paragraphs() {
        let backend = first_paragraph_only(|| None);
        let fixture = translate_file("file-error", &backend);
        let job = || fixture.controller.state().file_job.expect("job");
        wait("the failure", || job().state == "failed");
        assert!(job().message.is_some());
        assert_saves_the_finished_part(&fixture);
    }

    #[test]
    fn a_stopped_file_keeps_the_finished_paragraphs() {
        let backend = first_paragraph_only(|| {
            std::thread::sleep(Duration::from_millis(500));
            Some("Second paragraph.".to_string())
        });
        let fixture = translate_file("file-stop", &backend);
        let job = || fixture.controller.state().file_job.expect("job");
        wait("the first paragraph", || job().completed == 1);
        fixture.controller.cancel_file_translation();
        assert_eq!(job().state, "cancelled", "Stop answers at once");
        wait("the finished part", || job().output.is_some());
        assert_eq!(job().state, "cancelled");
        assert!(job().message.is_none());
        assert_saves_the_finished_part(&fixture);
    }

    #[test]
    fn a_file_without_a_translated_paragraph_offers_nothing_to_save() {
        for answer in [None, Some("???".to_string())] {
            let backend = FakeBackend::start_with(move |_| answer.clone());
            let fixture = translate_file("file-nothing", &backend);
            let job = || fixture.controller.state().file_job.expect("job");
            wait("the failure", || job().state == "failed");
            assert!(job().output.is_none() && !job().incomplete);
            assert!(job().message.is_some());
        }
    }

    #[test]
    fn an_unusable_shortcut_is_refused_and_nothing_is_saved() {
        let fixture = Fixture::new("hotkeys");
        let controller = &fixture.controller;
        controller
            .save_settings_json(&json!({ "temperature": 0.5 }))
            .expect("save");
        let before = controller.settings().clone();
        let file = fixture.directory.join("settings.json");
        let on_disk = std::fs::read_to_string(&file).expect("settings");

        // A key that cannot be registered, and a combination without Ctrl/Alt.
        for combo in [
            json!({"key": "е", "ctrl": true, "alt": true}),
            json!({"key": "t", "meta": true}),
        ] {
            let error = controller
                .save_settings_json(&json!({ "hotKey": combo, "temperature": 0.9 }))
                .expect_err("refused");
            assert!(!error.is_empty());
        }

        // The operating system refuses it.
        let (requests, received) = std::sync::mpsc::channel();
        controller.connect_hotkeys(requests);
        let answers = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for answer in [Err("taken".to_string()), Ok(())] {
                let HotkeyRequest::Install(change) = received.recv().expect("a request") else {
                    panic!("no recording was started");
                };
                asked.push((change.clipboard.display(), change.selection.display()));
                change
                    .reply
                    .expect("a reply channel")
                    .send(answer)
                    .expect("answer");
            }
            asked
        });
        let choice = json!({
            "hotKey": {"key": "k", "ctrl": true, "alt": true},
            "temperature": 0.9,
        });
        assert_eq!(
            controller.save_settings_json(&choice),
            Err("taken".to_string())
        );
        assert_eq!(*controller.settings(), before);
        assert_eq!(std::fs::read_to_string(&file).expect("settings"), on_disk);

        controller.save_settings_json(&choice).expect("accepted");
        assert_eq!(controller.settings().hot_key.key, "k");
        let asked = answers.join().expect("hotkey thread");
        assert_eq!(asked[1], ("Ctrl+Alt+K".into(), "Ctrl+Alt+D".into()));

        // Other settings do not involve the shortcuts.
        controller
            .save_settings_json(&json!({ "temperature": 0.4 }))
            .expect("saved without asking");
    }

    #[test]
    fn a_stored_shortcut_that_does_not_work_blocks_no_other_setting() {
        let fixture = Fixture::new("old-hotkey");
        let directory = fixture.directory.clone();
        std::fs::write(
            directory.join("settings.json"),
            json!({"hot_key": {"key": "е", "ctrl": true, "alt": true}}).to_string(),
        )
        .expect("seed");
        let reopened = Fixture::open(directory);
        reopened
            .controller
            .save_settings_json(&json!({ "temperature": 0.4 }))
            .expect("saved");
        assert_eq!(reopened.controller.settings().hot_key.key, "е");
    }

    /// The key could not be read at launch; saving a setting must not delete it.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_key_survives_the_next_save() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = Fixture::new("locked-key");
        fixture.configure(NOWHERE, |settings| {
            settings.provider = Provider::Groq;
            settings.api_key = "gsk-1".to_string();
        });
        let secrets = fixture.directory.join("secrets.json");
        let lock = |mode| {
            std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(mode))
                .expect("permissions")
        };
        lock(0o000);
        let reopened = Fixture::open(fixture.directory.clone());
        lock(0o600);
        reopened
            .controller
            .save_settings_json(&json!({ "temperature": 0.4 }))
            .expect("saved");
        assert_eq!(reopened.controller.provider_api_key(), "gsk-1");
    }

    /// Another program held settings.json at launch and has let it go since.
    #[cfg(unix)]
    #[test]
    fn settings_that_were_not_written_are_not_reported_as_saved() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = Fixture::new("unwritable-settings");
        fixture.configure(NOWHERE, |settings| settings.temperature = 0.25);
        let file = fixture.directory.join("settings.json");
        let lock = |mode| {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode))
                .expect("permissions")
        };
        lock(0o000);
        if std::fs::read(&file).is_ok() {
            return; // root ignores the mode
        }
        let reopened = Fixture::open(fixture.directory.clone());
        let before = reopened.controller.settings().clone();
        let mut fields = reopened.controller.settings_json();
        fields["temperature"] = json!(0.9);
        fields["apiKey"] = json!("new-key");
        let error = reopened
            .controller
            .save_settings_json(&fields)
            .expect_err("nothing was written");
        assert!(error.contains("could not be saved"), "{error}");
        assert_eq!(*reopened.controller.settings(), before, "Cancel works");
        let account = before.provider.key_account();
        assert_eq!(reopened.controller.inner.secrets.read(&account), "");

        // The same form again, now that the file can be written.
        lock(0o600);
        reopened
            .controller
            .save_settings_json(&fields)
            .expect("saved");
        let saved = AppSettings::load_from(&file);
        assert_eq!(saved.temperature, 0.9);
        assert_eq!(saved.base_url, NOWHERE, "the user's file was not replaced");
    }

    #[cfg(unix)]
    #[test]
    fn a_settings_file_locked_at_launch_is_not_replaced_by_defaults() {
        use std::os::unix::fs::PermissionsExt;

        type Change = fn(&AppController);
        let changes: [Change; 3] = [
            |controller| controller.set_style("literal"),
            |controller| controller.apply_model("other-model"),
            |controller| {
                // The dialog was filled with the defaults and sends all of them.
                let mut fields = controller.settings_json();
                fields["temperature"] = json!(0.9);
                controller.save_settings_json(&fields).expect("saved");
            },
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let fixture = Fixture::new("locked-settings");
            fixture.configure(NOWHERE, |settings| {
                settings.temperature = 0.25;
                settings.last_target_code = "pl".to_string();
                settings.last_tone = "formal".to_string();
            });
            let file = fixture.directory.join("settings.json");
            let lock = |mode| {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode))
                    .expect("permissions")
            };
            lock(0o000);
            let reopened = Fixture::open(fixture.directory.clone());
            lock(0o600);
            let controller = &reopened.controller;
            assert_ne!(controller.settings().base_url, NOWHERE);
            change(controller);

            let saved = AppSettings::load_from(&file);
            assert_eq!(saved.base_url, NOWHERE);
            assert_eq!(saved.last_target_code, "pl");
            let expected = [
                (0.25, "literal", "test-model"),
                (0.25, "auto", "other-model"),
                (0.9, "auto", "test-model"),
            ][index];
            assert_eq!(
                (
                    saved.temperature,
                    saved.last_style.as_str(),
                    saved.model.as_str()
                ),
                expected
            );
            let state = controller.state();
            assert_eq!(state.settings.base_url, NOWHERE);
            assert_eq!(
                (state.target_language.as_str(), state.tone.as_str()),
                ("pl", "formal")
            );
            assert_eq!(state.style, expected.1);
            assert!(state.settings_notice.is_none(), "nothing was lost");
        }
    }

    #[test]
    fn the_user_is_told_about_the_copy_of_a_damaged_settings_file() {
        let fixture = Fixture::new("damaged-settings");
        std::fs::write(fixture.directory.join("settings.json"), "{ damaged").expect("seed");
        let reopened = Fixture::open(fixture.directory.clone());
        let mut events = reopened.controller.subscribe();
        reopened.controller.set_style("literal");
        let notice = reopened
            .controller
            .state()
            .settings_notice
            .expect("a notice");
        assert!(notice.contains("settings.json.bak"), "{notice}");
        assert!(std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, AppEvent::StateChanged)));
    }

    #[test]
    fn a_malformed_settings_payload_is_an_error() {
        let fixture = Fixture::new("malformed");
        let controller = &fixture.controller;
        let before = controller.settings().clone();
        for payload in [json!({ "temperature": "warm" }), json!([1]), json!(null)] {
            assert!(
                controller.save_settings_json(&payload).is_err(),
                "{payload}"
            );
        }
        assert_eq!(*controller.settings(), before);
    }

    /// The shortcuts come back after every way a recording can end.
    #[test]
    fn a_recording_releases_the_shortcuts_until_it_ends_or_a_save() {
        let fixture = Fixture::new("recording");
        let controller = &fixture.controller;
        controller.set_hotkey_recording(true); // no owner yet: nothing to wait for
        controller.set_hotkey_recording(false);

        let (requests, received) = std::sync::mpsc::channel();
        controller.connect_hotkeys(requests);
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&log);
        std::thread::spawn(move || {
            for request in received {
                if let HotkeyRequest::Record { active, reply } = request {
                    seen.lock().expect("log").push(active);
                    let _ = reply.expect("a reply channel").send(());
                }
            }
        });
        controller.set_hotkey_recording(false); // a window that loses the focus
        assert!(log.lock().expect("log").is_empty());
        controller.set_hotkey_recording(true);
        controller.set_hotkey_recording(false);
        controller.set_hotkey_recording(true);
        controller
            .save_settings_json(&json!({ "temperature": 0.4 }))
            .expect("saved");
        assert_eq!(*log.lock().expect("log"), vec![true, false, true, false]);
    }

    /// Stop while the fallback has not produced anything yet.
    #[test]
    fn stopping_the_fallback_keeps_what_the_primary_finished() {
        let primary = first_paragraph_only(|| None);
        let backup = FakeBackend::start_with(|_| {
            std::thread::sleep(Duration::from_millis(500));
            Some("First paragraph.".to_string())
        });
        let fixture = Fixture::new("stop-fallback");
        fixture.configure(primary.base_url(), |settings| {
            settings.fallback_enabled = true;
            settings.fallback_provider = Provider::LmStudio;
            settings.fallback_base_url = backup.base_url().to_string();
            settings.fallback_model = "backup".to_string();
        });
        let controller = &fixture.controller;
        controller.set_source_text(TWO_PARAGRAPHS);
        controller.translate(true);
        wait("the fallback", || !backup.requests().is_empty());
        assert_eq!(controller.translated_text(), "First paragraph.");
        controller.cancel();
        let state = controller.state();
        assert_eq!(state.translated_text, "First paragraph.");
        assert!(state.incomplete && !state.using_fallback);
    }

    /// The pane shows the fallback's text, so Stop must name the fallback.
    #[test]
    fn stopping_the_fallback_after_it_got_further_labels_its_text() {
        let primary = first_paragraph_only(|| None);
        let backup = FakeBackend::start_with(|body| {
            if body.contains("Dritter") {
                std::thread::sleep(Duration::from_millis(500));
                return None;
            }
            let first = body.contains("Erster");
            Some(
                if first {
                    "First paragraph."
                } else {
                    "Second paragraph."
                }
                .to_string(),
            )
        });
        let fixture = Fixture::new("stop-further");
        fixture.configure(primary.base_url(), |settings| {
            settings.fallback_enabled = true;
            settings.fallback_provider = Provider::LmStudio;
            settings.fallback_base_url = backup.base_url().to_string();
            settings.fallback_model = "backup".to_string();
        });
        let controller = &fixture.controller;
        controller.set_source_text("Erster Absatz.\n\nZweiter Absatz.\n\nDritter Absatz.");
        controller.translate(true);
        wait("the last paragraph", || {
            backup
                .requests()
                .iter()
                .any(|body| body.contains("Dritter"))
        });
        controller.cancel();
        let state = controller.state();
        assert_eq!(
            state.translated_text,
            "First paragraph.\n\nSecond paragraph."
        );
        assert!(state.incomplete && state.using_fallback);
    }

    #[test]
    fn a_partial_result_is_never_taken_for_the_cached_one() {
        let backend = FakeBackend::start_with(|body| {
            if body.contains("Guten Morgen") {
                Some("Good morning.".to_string())
            } else {
                body.contains("Erster")
                    .then(|| "First paragraph.".to_string())
            }
        });
        let fixture = Fixture::new("stale-partial");
        fixture.configure(backend.base_url(), |_| {});
        let controller = &fixture.controller;
        let translate = |text: &str, expected: &str| {
            controller.set_source_text(text);
            controller.translate(false);
            wait(text, || !controller.state().is_translating);
            assert_eq!(controller.translated_text(), expected);
        };
        translate("Guten Morgen.", "Good morning.");
        translate(TWO_PARAGRAPHS, "First paragraph.");
        translate("Guten Morgen.", "Good morning.");
    }

    #[test]
    fn swapping_never_replaces_an_edited_text() {
        let backend = FakeBackend::start("Good morning.");
        let fixture = Fixture::new("swap-edited");
        fixture.configure(backend.base_url(), |_| {});
        let controller = &fixture.controller;
        controller.set_source_language("de");
        controller.set_source_text("Guten Morgen.");
        controller.translate(true);
        wait("the translation", || !controller.state().is_translating);
        controller.set_source_text("Guten Morgen, Anna.");
        controller.swap_languages();
        assert_eq!(controller.source_text(), "Guten Morgen, Anna.");
        assert_eq!(controller.state().source_language, "en");
        controller.cancel();

        // An entry of the history is a finished translation of its text.
        let entry = controller.history_search("").pop().expect("history");
        controller.load_history_entry(&entry.id);
        controller.swap_languages();
        assert_eq!(controller.source_text(), "Good morning.");
        controller.cancel();
    }

    #[test]
    fn numbers_do_not_make_a_failed_file_look_translated() {
        let backend = FakeBackend::start("???");
        let fixture = Fixture::new("file-numbers");
        fixture.configure(backend.base_url(), |_| {});
        let path = fixture.directory.join("report.txt");
        let job = || fixture.controller.state().file_job.expect("job");
        for (text, state) in [
            ("2024\n\nGuten Morgen.", "failed"),
            ("2024\n\n15 000", "done"),
        ] {
            std::fs::write(&path, text).expect("write the document");
            fixture.controller.start_file_translation(&path, Some("en"));
            wait("the end", || {
                ["failed", "done"].contains(&job().state.as_str())
            });
            assert_eq!(job().state, state);
            assert_eq!(job().output.is_some(), state == "done");
        }
    }

    #[test]
    fn every_setting_is_written_to_the_profile_that_was_opened() {
        let fixture = Fixture::new("profile");
        let entry = ModelCatalog::entries().last().expect("a catalogue entry");
        fixture.controller.apply_catalog_entry(entry);
        // English, because the language is shared with the tests running now.
        fixture.controller.set_interface_language(AppLanguage::En);
        let stored = AppSettings::load_from(&fixture.directory.join("settings.json"));
        assert_eq!(stored.model, entry.model_id);
        assert_eq!(stored.interface_language, AppLanguage::En);
    }

    #[test]
    fn the_state_snapshot_does_not_carry_the_history() {
        let fixture = Fixture::new("snapshot");
        fixture
            .controller
            .inner
            .history
            .add(HistoryEntry::simple("Hello", "Привіт", "uk"));
        let state = serde_json::to_string(&fixture.controller.state()).expect("json");
        assert!(!state.contains("Привіт") && !state.contains("\"history\""));
        assert_eq!(fixture.controller.history_search("").len(), 1);
    }

    #[test]
    fn the_shortcut_answers_even_for_the_same_text() {
        let fixture = Fixture::new("same-text");
        fixture.configure(NOWHERE, |_| {});
        let controller = &fixture.controller;
        controller.set_source_text("Hello");
        *fixture.desktop.clipboard.lock().expect("clipboard") = Some("Hello".to_string());
        let mut events = controller.subscribe();
        controller.translate_clipboard();
        let mut sources = 0;
        while let Ok(event) = events.try_recv() {
            sources += usize::from(matches!(event, AppEvent::SourceText { .. }));
        }
        assert_eq!(sources, 1);
        controller.cancel();
    }

    #[test]
    fn no_chunk_of_a_cancelled_rewrite_follows_the_cancel() {
        let backend = FakeBackend::start("A better draft of the text.");
        let fixture = Fixture::new("write-cancel");
        fixture.configure(backend.base_url(), |_| {});
        let controller = &fixture.controller;
        for round in 0..6 {
            let mut events = controller.subscribe();
            controller.write_text("My draft of the text.", "en");
            match events.try_recv() {
                Ok(AppEvent::Write { value }) => {
                    assert!(value.in_progress && value.output.is_empty());
                }
                other => panic!("the run must announce itself first: {other:?}"),
            }
            // Around the moment the answer arrives.
            std::thread::sleep(Duration::from_millis(60 * round));
            controller.cancel_write();
            while events.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(80));
            while let Ok(event) = events.try_recv() {
                assert!(
                    !matches!(event, AppEvent::Write { .. }),
                    "a late chunk in round {round}: {event:?}"
                );
            }
        }
    }
}
