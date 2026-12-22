//! Tauri v2 shell for DeepL-oFM.
//!
//! The shell owns the window, the tray, the global shortcuts and the bridge:
//! every command is a thin wrapper around [`ofm_app::AppController`], and every
//! state change reaches the frontend as an `app://event` payload. Building this
//! crate needs the platform WebView libraries, so it is excluded from the
//! workspace default members.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod updates;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ofm_app::{AppController, AppEvent};
use tauri::{Emitter, Manager};

/// Shared controller handed to every command.
pub struct Shared {
    pub controller: Arc<AppController>,
    /// Command-line actions awaiting consumption by the frontend.
    pub startup: Mutex<Startup>,
    pub updates: updates::Updates,
    quit: QuitGuard,
}

/// Command-line actions the window applies after it has loaded.
#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Startup {
    /// Open the model catalogue.
    pub catalog: bool,
    /// Text the Write tab should start with.
    pub write_text: Option<String>,
    /// Tab requested on the command line.
    pub tab: Option<String>,
    /// Document to translate. Only a second launch leaves it to the window,
    /// which asks before a running job or an unsaved result is replaced.
    pub open_file: Option<String>,
}

/// Parse the flags the Python build accepted so existing shortcuts keep working.
fn parse_arguments(arguments: &[String]) -> Option<Startup> {
    let mut startup = Startup::default();
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].as_str();
        let next = || arguments.get(index + 1).cloned();
        match argument {
            #[cfg(feature = "updater-smoke")]
            "--updater-smoke=install" | "--updater-smoke=reject" => {}
            "--prefill" | "--open-file" | "--translate-file" | "--write-text" | "--tab" => {
                let Some(value) = next() else {
                    eprintln!("{argument} needs a value");
                    break;
                };
                match argument {
                    "--tab" => startup.tab = Some(value),
                    "--write-text" => startup.write_text = Some(value),
                    "--open-file" | "--translate-file" => startup.open_file = Some(value),
                    // `--prefill` is applied to the controller before the
                    // webview loads, so it is not part of the payload.
                    _ => {}
                }
                index += 1;
            }
            "--catalog" => startup.catalog = true,
            // Handled by `main` before this runs.
            "--debug" | "--translate-clipboard" | "--connect" | "--load-fallback-models" => {}
            "--help" | "-h" => {
                println!(
                    "DeepL-oFM\n\n\
                     --prefill <text>          start with this text\n\
                     --tab <translate|files|write|history>\n\
                     --open-file <path>        translate a document at launch\n\
                     --translate-file <path>   same as --open-file\n\
                     --write-text <text>       open Write with a draft\n\
                     --translate-clipboard     translate the clipboard at launch\n\
                     --connect                 connect and load the model list\n\
                     --load-fallback-models    load the fallback model list\n\
                     --catalog                 open the model catalogue\n\
                     --debug                   verbose log"
                );
                return None;
            }
            other => eprintln!("unknown argument: {other}"),
        }
        index += 1;
    }
    Some(startup)
}

/// Controller mutations requested on the command line.
fn apply_startup_actions(controller: &Arc<AppController>, arguments: &[String]) {
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--prefill" => {
                if let Some(value) = arguments.get(index + 1) {
                    controller.set_tab("translate");
                    controller.set_source_text(value);
                    index += 1;
                }
            }
            "--tab" => {
                if let Some(value) = arguments.get(index + 1) {
                    controller.set_tab(value);
                    index += 1;
                }
            }
            // The caller decides when the document is translated.
            "--open-file" | "--translate-file" => index += 1,
            "--write-text" if arguments.get(index + 1).is_some() => {
                controller.set_tab("write");
                index += 1;
            }
            "--translate-clipboard" => controller.translate_clipboard(),
            "--connect" => controller.connect_and_load_models(),
            "--load-fallback-models" => controller.load_fallback_models(),
            _ => {}
        }
        index += 1;
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some(mut startup) = parse_arguments(&arguments) else {
        return;
    };
    let open_file = startup.open_file.take();
    let debug = arguments.iter().any(|argument| argument == "--debug");
    let console =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(if debug {
            "debug"
        } else {
            "info"
        }))
        .build();
    let max_level = console.filter();
    let log_path = ofm_platform::logging::install(console, max_level);
    ofm_platform::logging::install_panic_hook(&log_path);
    log::info!("DeepL-oFM starting; log file: {}", log_path.display());

    let controller = Arc::new(AppController::new());

    let context = tauri::generate_context!();
    let mut builder = tauri::Builder::default();
    if updates::enabled(context.config()) {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    builder
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let arguments = argv.get(1..).unwrap_or_default();
            let Some(startup) = parse_arguments(arguments) else {
                return;
            };
            show_main_window(app);
            let shared = app.state::<Shared>();
            apply_startup_actions(&shared.controller, arguments);
            if startup.catalog
                || startup.write_text.is_some()
                || startup.tab.is_some()
                || startup.open_file.is_some()
            {
                {
                    let mut pending = shared.startup.lock().unwrap_or_else(|p| p.into_inner());
                    pending.catalog |= startup.catalog;
                    if startup.tab.is_some() || startup.write_text.is_some() {
                        pending.tab = startup.tab;
                    }
                    if startup.write_text.is_some() {
                        pending.write_text = startup.write_text;
                    }
                    if let Some(path) = startup.open_file {
                        // Relative to the folder of the other process.
                        let path = Path::new(&cwd).join(path);
                        pending.open_file = Some(path.to_string_lossy().into_owned());
                    }
                }
                let _ = app.emit("app://event", serde_json::json!({ "type": "startup" }));
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Shared {
            controller: Arc::clone(&controller),
            startup: Mutex::new(startup),
            updates: updates::Updates::default(),
            quit: QuitGuard::default(),
        })
        .setup(move |app| {
            install_tray(&app.handle().clone())?;
            install_hotkeys(&app.handle().clone(), Arc::clone(&controller));

            // Forward controller events to the webview and keep the tray in sync.
            let handle = app.handle().clone();
            let mut events = controller.subscribe();
            let tray_controller = Arc::clone(&controller);
            let tray_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match events.recv().await {
                        Ok(event) => {
                            if matches!(event, AppEvent::Settings { .. }) {
                                sync_tray_visibility(&tray_handle, &tray_controller);
                            }
                            if matches!(event, AppEvent::InterfaceLanguage { .. }) {
                                translate_tray(&tray_handle);
                            }
                            if let Ok(payload) = serde_json::to_value(&event) {
                                let _ = handle.emit("app://event", payload);
                            }
                        }
                        // A slow frontend may miss events; the next one carries
                        // enough information for it to refresh the whole state.
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            // Probe at launch like the Python build, then warm a local model up
            // only when the setting asks for it.
            controller.check_connection();
            controller.warm_up();
            apply_startup_actions(&controller, &arguments);
            if let Some(path) = &open_file {
                controller.set_tab("files");
                controller.start_file_translation(Path::new(path), None);
            }
            #[cfg(feature = "updater-smoke")]
            updates::run_smoke(app.handle(), &arguments);
            sync_tray_visibility(&app.handle().clone(), &controller);
            Ok(())
        })
        .on_window_event(|window, event| {
            let controller = window.app_handle().state::<Shared>().controller.clone();
            match event {
                // The recorder is out of reach now: the shortcuts work again.
                tauri::WindowEvent::Focused(false) => controller.set_hotkey_recording(false),
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    controller.set_hotkey_recording(false);
                    api.prevent_close();
                    // Closing hides the window when the app lives in the tray;
                    // on macOS a window-less app stays reachable in the Dock.
                    if controller.show_in_menu_bar() || cfg!(target_os = "macos") {
                        let _ = window.hide();
                    } else {
                        request_quit(window.app_handle());
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::get_startup,
            commands::configure_updater,
            commands::check_for_updates,
            commands::download_update,
            commands::install_update,
            commands::translate_text,
            commands::cancel,
            commands::set_source_text,
            commands::set_source_language,
            commands::set_target_language,
            commands::swap_languages,
            commands::set_style,
            commands::set_tone,
            commands::set_result_view,
            commands::clear_source,
            commands::copy_translation,
            commands::copy_source,
            commands::translate_clipboard,
            commands::translate_selection,
            commands::speak,
            commands::stop_speaking,
            commands::check_connection,
            commands::connect_and_load_models,
            commands::load_fallback_models,
            commands::apply_catalog_entry,
            commands::apply_model,
            commands::get_catalog,
            commands::get_diagnostics,
            commands::get_settings,
            commands::save_settings,
            commands::get_login_item,
            commands::set_login_item,
            commands::open_login_item_settings,
            commands::set_interface_language,
            commands::set_tab,
            commands::translate_file,
            commands::select_file,
            commands::cancel_file_translation,
            commands::save_translated_file,
            commands::clear_file_job,
            commands::write_text,
            commands::cancel_write,
            commands::history_list,
            commands::history_search,
            commands::history_delete,
            commands::history_clear,
            commands::load_history_entry,
            commands::list_models,
            commands::list_voices,
            commands::pick_save_path,
            commands::preview_prompt,
            commands::read_clipboard,
            commands::copy_text,
            commands::open_url,
            commands::reveal_in_folder,
            commands::pick_file,
            commands::get_translations,
            commands::set_hotkey_recording,
            commands::quit_app,
        ])
        .build(context)
        .expect("failed to build DeepL-oFM")
        .run(|app, event| {
            // macOS: clicking the Dock icon with no window reopens it.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } = event
            {
                if !has_visible_windows {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

/// Register both global shortcuts and dispatch them from a polling thread.
fn install_hotkeys(app: &tauri::AppHandle, controller: Arc<AppController>) {
    use ofm_platform::hotkeys::{
        run_hotkey_loop, HotkeyManager, HotkeyRequest, MESSAGE_UNSUPPORTED,
    };
    use std::sync::mpsc::channel;

    if !HotkeyManager::is_supported() {
        controller.set_hotkey_message("clipboard", Some(ofm_app::localized(MESSAGE_UNSUPPORTED)));
        return;
    }

    // `GlobalHotKeyManager` owns a message window and is neither `Send` nor
    // `Sync`, so it cannot be shared: one thread owns it and everything else
    // reaches it through a channel. Registration and polling happen on that
    // thread, which is also where the OS expects them.  The captures
    // themselves run on worker threads: a slow clipboard read or a panicking
    // conversion must never stop the loop that keeps the shortcuts alive.
    let (updates, changes) = channel::<HotkeyRequest>();
    let settings = controller.state().settings;
    let _ = updates.send((settings.hot_key, settings.selection_hot_key).into());
    // The settings dialog waits for the answer before anything is saved.
    controller.connect_hotkeys(updates.clone());

    // Forward every settings change to the owning thread.
    let mut events = controller.subscribe();
    let watch_controller = Arc::clone(&controller);
    let settings_updates = updates.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(AppEvent::Settings { .. }) => {
                    let settings = watch_controller.state().settings;
                    if settings_updates
                        .send((settings.hot_key, settings.selection_hot_key).into())
                        .is_err()
                    {
                        log::warn!("the hotkey thread is gone; shortcut changes cannot be applied");
                        break;
                    }
                }
                // A burst may overflow the channel; skipping one must not stop
                // the watcher, or shortcut changes would stop registering.
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    log::warn!("the controller event stream closed; shortcut changes stop here");
                    break;
                }
            }
        }
    });

    let dispatch_controller = Arc::clone(&controller);
    let dispatch_app = app.clone();
    let report_controller = Arc::clone(&controller);
    let spawned = std::thread::Builder::new()
        .name("ofm-hotkeys-loop".to_string())
        .spawn(move || {
            log::info!("global hotkey thread started");
            let manager = HotkeyManager::new();

            // The loop returns only when the stop flag is set (tests); the
            // shell passes `None`, so reaching the line after it is itself a
            // bug worth an error line in the log.
            let exit = run_hotkey_loop(
                manager,
                &changes,
                move |action| {
                    // Read the foreground selection before activating our window.
                    match action {
                        "clipboard" => dispatch_controller.translate_clipboard(),
                        "selection" => dispatch_controller.translate_selection(),
                        other => log::debug!("unhandled hotkey action: {other}"),
                    }
                    show_main_window(&dispatch_app);
                },
                move |action, combo, result| {
                    report_controller.set_hotkey_message(
                        action,
                        result
                            .err()
                            .map(|error| error.message_with(&combo.display())),
                    );
                },
                None,
            );
            log::error!(
                "global hotkey loop exited ({exit:?}); global shortcuts are no longer registered"
            );
        });

    if let Err(error) = spawned {
        log::error!("could not start the global hotkey thread: {error}");
        controller.set_hotkey_message(
            "clipboard",
            Some(ofm_app::localized("Global shortcuts could not be started.")),
        );
        controller.set_hotkey_message(
            "selection",
            Some(ofm_app::localized("Global shortcuts could not be started.")),
        );
    }
}

/// The window operations that bring the app to the front.
trait Reveal {
    fn restore(&self);
    fn show(&self);
    fn focus(&self);
}

impl<R: tauri::Runtime> Reveal for tauri::WebviewWindow<R> {
    fn restore(&self) {
        let _ = self.unminimize();
    }

    fn show(&self) {
        let _ = tauri::WebviewWindow::show(self);
    }

    fn focus(&self) {
        let _ = self.set_focus();
    }
}

/// Bring a hidden or minimised window to the front.
///
/// Windows counts a minimised window as visible: showing it does nothing and
/// focusing it is skipped, so it has to be restored first.
fn reveal(window: &impl Reveal) {
    window.restore();
    window.show();
    window.focus();
}

/// Show and focus the main window.
///
/// Shared by the tray, the shortcuts and a second launch of the app so that
/// they cannot drift apart.
fn show_main_window<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        reveal(&window);
    }
}

/// Show or hide the tray icon to match the setting.
fn sync_tray_visibility(app: &tauri::AppHandle, controller: &Arc<AppController>) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_visible(controller.show_in_menu_bar());
    }
}

/// Menu-bar icon with "Show" and "Quit", mirroring the macOS app.
fn install_tray(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let [show, quit] = tray_texts();
    let show = MenuItem::with_id(app, "show", show, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;

    // The Windows convention - left click opens the window, right click opens
    // the menu - is not the macOS one: a menu-bar icon there is expected to
    // drop its menu on any click, which is what the Swift original does.  Linux
    // sits with macOS: libappindicator does not deliver click events at all, so
    // the menu is the only way in.
    let left_click_opens = cfg!(windows);

    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .tooltip("DeepL-oFM")
        .show_menu_on_left_click(!left_click_opens)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main_window(app),
            "quit" => request_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // `cfg!` is a compile-time literal, so the closure captures nothing;
            // a local `bool` here would have to live for 'static.
            if !cfg!(windows) {
                return;
            }
            // Windows reports both the press and the release; acting on both
            // would open the window twice per click.  A double click emits the
            // click pair first and then its own event, which is deliberately
            // ignored so the window cannot be shown and then hidden again.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    app.manage(TrayMenu { show, quit });
    Ok(())
}

/// The tray menu entries, kept to change their language.
struct TrayMenu {
    show: tauri::menu::MenuItem<tauri::Wry>,
    quit: tauri::menu::MenuItem<tauri::Wry>,
}

/// "Show" and "Quit" in the interface language.
fn tray_texts() -> [String; 2] {
    ["Show DeepL-oFM", "Quit DeepL-oFM"].map(ofm_app::localized)
}

fn translate_tray(app: &tauri::AppHandle) {
    if let Some(menu) = app.try_state::<TrayMenu>() {
        let [show, quit] = tray_texts();
        let _ = menu.show.set_text(show);
        let _ = menu.quit.set_text(quit);
    }
}

/// How soon a second quit means "yes, really".
const QUIT_AGAIN: Duration = Duration::from_secs(10);

/// A second click this soon is a double click, not an answer.
const QUIT_DOUBLE_CLICK: Duration = Duration::from_secs(1);

/// Holds a quit back once while a document would be lost.
///
/// The window asks the user. A window that does not answer cannot keep the app
/// open: quitting again within [`QUIT_AGAIN`] always works.
#[derive(Default)]
struct QuitGuard(Mutex<Option<Instant>>);

impl QuitGuard {
    fn allows(&self, would_lose_work: bool, now: Instant) -> bool {
        let mut asked = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if !would_lose_work {
            return true;
        }
        match asked.map(|at| now.saturating_duration_since(at)) {
            Some(waited) if waited < QUIT_DOUBLE_CLICK => false,
            Some(waited) if waited < QUIT_AGAIN => true,
            _ => {
                *asked = Some(now);
                false
            }
        }
    }
}

/// Quit, or let the window ask first when a document is running or not saved.
fn request_quit(app: &tauri::AppHandle) {
    let shared = app.state::<Shared>();
    let job = shared.controller.state().file_job;
    let would_lose_work = job.is_some_and(|job| job.would_be_lost());
    if shared.quit.allows(would_lose_work, Instant::now()) {
        updates::quit(app);
        return;
    }
    show_main_window(app);
    let event = serde_json::to_value(AppEvent::QuitRequested).unwrap_or_default();
    let _ = app.emit("app://event", event);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Behaves like tao on Windows.
    #[derive(Default)]
    struct FakeWindow {
        minimised: RefCell<bool>,
        visible: RefCell<bool>,
        focused: RefCell<bool>,
    }

    impl Reveal for FakeWindow {
        fn restore(&self) {
            self.minimised.replace(false);
        }

        fn show(&self) {
            self.visible.replace(true);
        }

        fn focus(&self) {
            let reachable = *self.visible.borrow() && !*self.minimised.borrow();
            self.focused.replace(reachable);
        }
    }

    #[test]
    fn a_document_from_the_command_line_is_left_to_the_window() {
        for flag in ["--open-file", "--translate-file"] {
            let arguments = [flag, "report.docx", "--tab", "files"].map(String::from);
            let startup = parse_arguments(&arguments).expect("startup");
            let payload = serde_json::to_value(startup).expect("json");
            assert_eq!(payload["openFile"], "report.docx");
            assert_eq!(payload["tab"], "files");
        }
    }

    #[test]
    fn quitting_asks_once_when_a_document_would_be_lost() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        assert!(QuitGuard::default().allows(false, start));

        let guard = QuitGuard::default();
        assert!(!guard.allows(true, start));
        let double_click = start + Duration::from_millis(300);
        assert!(!guard.allows(true, double_click), "nobody read it yet");
        assert!(!guard.allows(true, after(11)), "asked again after a while");
        assert!(guard.allows(true, after(15)), "the user insists");

        let event = serde_json::to_value(AppEvent::QuitRequested).expect("json");
        assert_eq!(event, serde_json::json!({ "type": "quitRequested" }));
    }

    #[test]
    fn the_tray_menu_speaks_the_interface_language() {
        use ofm_i18n::{set_language, AppLanguage};
        for (language, expected) in [
            (AppLanguage::En, ["Show DeepL-oFM", "Quit DeepL-oFM"]),
            (AppLanguage::Uk, ["Показати DeepL-oFM", "Вийти з DeepL-oFM"]),
            (AppLanguage::De, ["DeepL-oFM anzeigen", "DeepL-oFM beenden"]),
        ] {
            set_language(language);
            assert_eq!(tray_texts(), expected);
        }
    }

    #[test]
    fn a_minimised_window_comes_back() {
        for (minimised, visible) in [(true, true), (false, false), (true, false)] {
            let window = FakeWindow {
                minimised: RefCell::new(minimised),
                visible: RefCell::new(visible),
                ..FakeWindow::default()
            };
            reveal(&window);
            assert!(*window.focused.borrow());
        }
    }
}
