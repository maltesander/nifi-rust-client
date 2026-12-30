#![cfg(not(feature = "dynamic"))]

use nifi_rust_client::config::auth::{PasswordAuth, StaticTokenAuth};

#[test]
fn password_auth_debug_masks_password() {
    let auth = PasswordAuth::new("alice", "hunter2");
    let rendered = format!("{auth:?}");
    assert!(
        rendered.contains("alice"),
        "username should appear in debug output: {rendered}"
    );
    assert!(
        !rendered.contains("hunter2"),
        "raw password must not appear in debug output: {rendered}"
    );
    assert!(
        rendered.contains("REDACTED"),
        "debug output should mark the password REDACTED: {rendered}"
    );
}

#[test]
fn static_token_auth_debug_masks_token() {
    let auth = StaticTokenAuth::new("super-secret-jwt");
    let rendered = format!("{auth:?}");
    assert!(
        !rendered.contains("super-secret-jwt"),
        "raw token must not appear in debug output: {rendered}"
    );
    assert!(
        rendered.contains("REDACTED"),
        "debug output should mark the token REDACTED: {rendered}"
    );
}

#[test]
fn builder_and_client_debug_mask_url_passwords() {
    let proxy = |user: &str| url::Url::parse(&format!("http://{user}:hunter2@proxy:3128")).unwrap();
    let builder = nifi_rust_client::NifiClientBuilder::new("https://base:hunter2@nifi:8443")
        .unwrap()
        .proxy(proxy("all"))
        .http_proxy(proxy("http"))
        .https_proxy(proxy("https"));
    let rendered = format!("{builder:?}");
    assert!(!rendered.contains("hunter2"), "{rendered}");
    assert!(rendered.contains("proxy:3128"), "{rendered}");

    let rendered = format!("{:?}", builder.build().unwrap());
    assert!(!rendered.contains("hunter2"), "{rendered}");
}
