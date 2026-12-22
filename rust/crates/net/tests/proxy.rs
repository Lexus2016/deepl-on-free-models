//! The system proxy and the servers behind it.
//!
//! A binary of its own: the tests change the environment of their process. The
//! fake server plays the proxy, so a cloud provider can be tested here too.

mod support;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ofm_config::{BackendConfig, BackendKind};
use ofm_i18n::LanguageTable;
use ofm_net::{
    CancelFlag, ErrorKind, PartialFn, TranslateRequest, TranslationError, TranslationOutput,
    Translator,
};
use ofm_text::{TranslationStyle, TranslationTone};
use support::{sse_done, sse_frame, FakeServer, Reply};

const CLOUD: &str = "cloud.test";

/// A translator that finds `proxy` in the system settings. Windows reports its
/// proxy through the same matcher as these variables.
fn translator_behind(proxy: &str) -> Translator {
    static ENVIRONMENT: Mutex<()> = Mutex::new(());
    let _guard = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    std::env::set_var("HTTP_PROXY", proxy);
    std::env::remove_var("NO_PROXY");
    std::env::remove_var("no_proxy");
    Translator::new()
}

fn config(host: &str, server: &FakeServer) -> BackendConfig {
    BackendConfig {
        kind: BackendKind::OpenAI,
        base_url: format!("http://{host}:{}/v1", server.address().port()),
        model: "model".to_string(),
        ..BackendConfig::default()
    }
}

async fn translate(
    proxy: &FakeServer,
    config: &BackendConfig,
    text: &str,
    on_partial: Option<PartialFn>,
    cancel: Option<CancelFlag>,
) -> Result<TranslationOutput, TranslationError> {
    translator_behind(&proxy.url())
        .translate(TranslateRequest {
            text,
            source: &LanguageTable::AUTO,
            source_explicit: false,
            target: LanguageTable::get("en").expect("language"),
            style: TranslationStyle::Auto,
            tone: TranslationTone::Standard,
            config,
            fallback: None,
            cancel,
            on_progress: None,
            on_partial,
            fallback_shown: None,
        })
        .await
}

#[tokio::test]
async fn a_local_server_is_reached_past_the_system_proxy() {
    let server = FakeServer::start(|_| {
        Reply::json(200, &serde_json::json!({"models": [{"name": "hy-mt2:7b"}]}))
    })
    .await;
    // Nothing listens on port 1.
    let translator = translator_behind("http://127.0.0.1:1");
    for host in ["127.0.0.1", "localhost"] {
        let config = BackendConfig {
            kind: BackendKind::Ollama,
            base_url: format!("http://{host}:{}", server.address().port()),
            ..config(host, &server)
        };
        let models = translator.list_models(&config).await.expect(host);
        assert_eq!(models, vec!["hy-mt2:7b"]);
    }
}

#[tokio::test]
async fn a_server_in_the_local_network_is_not_asked_through_the_proxy() {
    let proxy = FakeServer::start(|_| Reply::json(200, &serde_json::json!({"data": []}))).await;
    let translator = translator_behind(&proxy.url());
    // Nobody answers at the link-local address.
    for (host, through_proxy) in [("169.254.255.254", 0), (CLOUD, 1)] {
        let config = config(host, &proxy);
        let models = translator.list_models(&config);
        let _ = tokio::time::timeout(Duration::from_millis(500), models).await;
        assert_eq!(proxy.request_count(), through_proxy, "{host}");
    }
}

/// Three requests at a time to a cloud provider, one to a local model; the
/// finished paragraphs arrive in order and survive the failure of a later one.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn blocks_run_in_parallel_for_cloud_providers_and_arrive_in_order() {
    for (cloud, expected_parallel) in [(true, 3), (false, 1)] {
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let (in_handler, seen) = (Arc::clone(&running), Arc::clone(&most));
        let server = FakeServer::start(move |request| {
            let now = in_handler.fetch_add(1, Ordering::SeqCst) + 1;
            seen.fetch_max(now, Ordering::SeqCst);
            let text = request.content().to_string();
            let (answer, pause) = match text.rsplit("\n\n").next().unwrap_or_default() {
                "Erster Absatz." => (Some("First paragraph."), 300),
                "Zweiter Absatz." => (Some("Second paragraph."), 100),
                "Dritter Absatz." => (Some("Third paragraph."), 200),
                _ => (None, 300),
            };
            tokio::task::block_in_place(|| std::thread::sleep(Duration::from_millis(pause)));
            in_handler.fetch_sub(1, Ordering::SeqCst);
            match answer {
                Some(answer) => Reply::stream(vec![sse_frame(answer), sse_done()]),
                None => Reply::status(400),
            }
        })
        .await;
        let config = config(if cloud { CLOUD } else { "127.0.0.1" }, &server);
        let partials = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&partials);
        let on_partial: PartialFn =
            Arc::new(move |text: &str| log.lock().expect("partials").push(text.to_string()));
        let output = translate(
            &server,
            &config,
            "Erster Absatz.\n\nZweiter Absatz.\n\nDritter Absatz.\n\nVierter Absatz.",
            Some(on_partial),
            None,
        )
        .await
        .expect("the finished part");

        assert_eq!(
            *partials.lock().expect("partials"),
            vec![
                "First paragraph.",
                "First paragraph.\n\nSecond paragraph.",
                "First paragraph.\n\nSecond paragraph.\n\nThird paragraph.",
            ]
        );
        assert_eq!(
            output.interrupted_by.expect("the reason").kind,
            ErrorKind::Http
        );
        assert_eq!(output.warnings, 1);
        assert_eq!(most.load(Ordering::SeqCst), expected_parallel);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_stops_every_parallel_block() {
    let server = FakeServer::start(|_| {
        Reply::slow_stream(vec![sse_frame("Text."), sse_done()], Duration::from_secs(2))
    })
    .await;
    let config = config(CLOUD, &server);
    let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        flag.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let text = ["Ein Absatz."; 12].join("\n\n");
    let error = translate(&server, &config, &text, None, Some(cancel))
        .await
        .expect_err("cancelled");
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(1));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        server.request_count(),
        3,
        "no block starts after the cancel"
    );
}
