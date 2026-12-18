use soranix_core::{http_server::StreamProxyRegistry, navidrome::NavidromeClient, storage::NoopLocker};
use std::sync::Arc;

fn client(dir: &tempfile::TempDir) -> Arc<NavidromeClient> {
    NavidromeClient::new(
        dir.path().to_owned(),
        Arc::new(NoopLocker),
        reqwest::Client::new(),
        StreamProxyRegistry::new(),
    )
}

#[tokio::test]
async fn invalid_certificate_never_saves_a_login() {
    let dir = tempfile::tempdir().unwrap();
    let nd = client(&dir);
    for (url, expected) in [
        ("http://localhost", "HTTPS"),
        ("https://localhost", "PEM"),
    ] {
        let err = nd.set_login(url, "test", "test", "invalid".into()).await.unwrap_err();
        assert!(err.to_string().contains(expected));
        assert!(!nd.signed_in());
        assert!(!dir.path().join("navidrome.json").exists());
    }
}

#[tokio::test]
#[ignore = "requires a local HTTPS test server with a private CA and a mock Subsonic ping"]
async fn private_ca_follows_only_the_successful_login() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("https://127.0.0.1:{}", std::env::var("TEST_HTTPS_PORT").unwrap());
    let pem = std::fs::read_to_string(std::env::var("TEST_CA_PEM").unwrap()).unwrap();
    let nd = client(&dir);
    assert!(nd.set_login(&url, "test", "test", String::new()).await.is_err());
    nd.set_login(&url, "test", "test", pem).await.unwrap();
    assert!(nd.ping().await.unwrap());
    drop(nd);
    let restored = client(&dir);
    assert!(restored.ping().await.unwrap());
    restored.logout();
    assert!(!client(&dir).signed_in());
    assert!(restored.set_login(&url, "test", "test", String::new()).await.is_err());
}
