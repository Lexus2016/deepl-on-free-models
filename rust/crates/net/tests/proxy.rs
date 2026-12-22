//! A system proxy must not get between the app and a model on this computer.
//!
//! The only test of this binary: it changes the environment of its process.

mod support;

use ofm_config::{BackendConfig, BackendKind};
use ofm_net::Translator;
use support::{FakeServer, Reply};

#[tokio::test]
async fn a_local_server_is_reached_past_the_system_proxy() {
    // Nothing listens on port 1. Windows reports its proxy settings through the
    // same matcher as these variables.
    std::env::set_var("HTTP_PROXY", "http://127.0.0.1:1");
    std::env::remove_var("NO_PROXY");
    std::env::remove_var("no_proxy");
    let server = FakeServer::start(|_| {
        Reply::json(200, &serde_json::json!({"models": [{"name": "hy-mt2:7b"}]}))
    })
    .await;
    let translator = Translator::new();
    for host in ["127.0.0.1", "localhost"] {
        let config = BackendConfig {
            kind: BackendKind::Ollama,
            base_url: format!("http://{host}:{}", server.address().port()),
            model: "hy-mt2:7b".to_string(),
            ..BackendConfig::default()
        };
        let models = translator.list_models(&config).await.expect(host);
        assert_eq!(models, vec!["hy-mt2:7b"]);
    }
}
