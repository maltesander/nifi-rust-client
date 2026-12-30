//! End-to-end behaviour of the `nifictl` binary against a mock NiFi.

#![allow(clippy::unwrap_used)]

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{nifictl, nifictl_in};
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ── Helpers ────────────────────────────────────────────────────────────────

/// A JWT that expires in one hour. `sub` makes tokens distinguishable.
fn jwt(sub: &str) -> String {
    let exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
    format!(
        "{}.{}.sig",
        part(json!({ "alg": "HS256" })),
        part(json!({ "sub": sub, "exp": exp }))
    )
}

fn about() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "about": { "title": "NiFi", "version": "2.13.0" }
    }))
}

/// A mock NiFi that answers the version probe for any caller.
async fn nifi() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(about())
        .mount(&server)
        .await;
    server
}

/// Make `server` hand out `token` on login.
async fn mount_login(server: &MockServer, token: &str) {
    Mock::given(method("POST"))
        .and(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(201).set_body_string(token))
        .mount(server)
        .await;
}

async fn count(server: &MockServer, verb: &str, url_path: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == verb && r.url.path() == url_path)
        .count()
}

async fn logins(server: &MockServer) -> usize {
    count(server, "POST", "/nifi-api/access/token").await
}

/// `true` if any request to `server` carried `token` as bearer token.
async fn saw_token(server: &MockServer, token: &str) -> bool {
    let expected = format!("Bearer {token}");
    server.received_requests().await.unwrap().iter().any(|r| {
        r.headers
            .get("authorization")
            .is_some_and(|v| v == expected.as_str())
    })
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_ok(output: &Output) {
    assert!(output.status.success(), "stderr: {}", stderr(output));
}

/// Run `cmd` with `input` piped to stdin.
fn run_with_stdin(mut cmd: Command, input: &str) -> Output {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Write a config with one password context named `ctx` for user `admin`.
fn password_config(dir: &Path, url: &str, extra: &str) -> PathBuf {
    let file = dir.join("config.toml");
    std::fs::write(
        &file,
        format!(
            "current_context = \"ctx\"\n[[contexts]]\nname = \"ctx\"\nurl = \"{url}\"\n\
             [contexts.auth]\ntype = \"password\"\nusername = \"admin\"\n{extra}\n"
        ),
    )
    .unwrap();
    file
}

/// Log in as admin through the config context, which fills the token cache.
fn login(home: &Path, config: &Path) {
    let output = nifictl_in(home)
        .env("NIFI_PASSWORD", "pw")
        .arg("--config")
        .arg(config)
        .args(["--username", "admin", "login"])
        .output()
        .unwrap();
    assert_ok(&output);
}

/// `nifictl --url <server> --token t <args>`
fn with_token(server: &MockServer, args: &[&str]) -> Command {
    let mut cmd = nifictl();
    cmd.args(["--url", &server.uri(), "--token", "t"])
        .args(args);
    cmd
}

// ── NiFi versions ──────────────────────────────────────────────────────────

/// The setting has no effect any more, but configs that have it stay valid.
#[tokio::test]
async fn version_strategy_is_accepted_and_warned_about() {
    let server = nifi().await;
    let dir = tempfile::tempdir().unwrap();
    let config = password_config(dir.path(), &server.uri(), "password_env = \"PW\"");
    let text = std::fs::read_to_string(&config).unwrap();
    let text = text.replace(
        "[contexts.auth]",
        "version_strategy = \"closest\"\n[contexts.auth]",
    );
    std::fs::write(&config, text).unwrap();
    mount_login(&server, &jwt("admin")).await;

    let output = nifictl_in(dir.path())
        .env("PW", "pw")
        .arg("--config")
        .arg(&config)
        .arg("status")
        .output()
        .unwrap();
    assert_ok(&output);
    serde_json::from_str::<Value>(&stdout(&output)).unwrap();
    assert_eq!(stderr(&output).matches("version_strategy").count(), 1);
}

#[tokio::test]
async fn unknown_enum_argument_is_rejected() {
    let server = nifi().await;
    let args = [
        "systemdiagnostics",
        "get-system-diagnostics",
        "--diagnostic-level",
        "FOO",
    ];
    let output = with_token(&server, &args).output().unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("VERBOSE"), "{}", stderr(&output));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn enum_argument_is_sent() {
    let server = nifi().await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/system-diagnostics"))
        .and(query_param("diagnosticLevel", "VERBOSE"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let args = [
        "systemdiagnostics",
        "get-system-diagnostics",
        "--diagnostic-level",
        "VERBOSE",
    ];
    assert_ok(&with_token(&server, &args).output().unwrap());
}

#[tokio::test]
async fn too_old_server_names_the_needed_version() {
    let server = MockServer::start().await;
    Mock::given(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "about": { "title": "NiFi", "version": "2.8.0" }
        })))
        .mount(&server)
        .await;
    let output = with_token(&server, &["connectors", "get-connector", "c"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("2.9 or newer"),
        "{}",
        stderr(&output)
    );
}

/// Reading the version needs a permission that other commands do not need.
#[tokio::test]
async fn cached_token_works_for_a_user_who_may_not_read_the_version() {
    let server = MockServer::start().await;
    mount_login(&server, &jwt("admin")).await;
    Mock::given(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(path("/nifi-api/processors/p"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "p" })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let config = password_config(dir.path(), &server.uri(), "");
    login(dir.path(), &config);

    let output = nifictl_in(dir.path())
        .arg("--config")
        .arg(&config)
        .args(["--username", "admin", "processors", "get-processor", "p"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(logins(&server).await, 1);
}

/// The server has accepted the token, and most commands do not need the version.
#[tokio::test]
async fn cached_token_works_if_the_version_cannot_be_read() {
    let server = MockServer::start().await;
    mount_login(&server, &jwt("admin")).await;
    Mock::given(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "about": { "title": "NiFi", "version": "abc" }
        })))
        .mount(&server)
        .await;
    Mock::given(path("/nifi-api/processors/p"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "p" })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let config = password_config(dir.path(), &server.uri(), "");
    login(dir.path(), &config);

    let output = nifictl_in(dir.path())
        .arg("--config")
        .arg(&config)
        .args(["processors", "get-processor", "p"])
        .output()
        .unwrap();
    assert_ok(&output);
}

// ── Responses that are not a named JSON type ───────────────────────────────

#[tokio::test]
async fn text_response_is_printed_without_json_quotes() {
    let server = nifi().await;
    Mock::given(path("/nifi-api/flow/client-id"))
        .respond_with(ResponseTemplate::new(200).set_body_string("client-42"))
        .mount(&server)
        .await;
    let output = with_token(&server, &["flow", "generate-client-id"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(stdout(&output), "client-42\n");
}

#[tokio::test]
async fn binary_response_reaches_stdout_unmodified() {
    let bytes: Vec<u8> = vec![0, 159, 146, 150, b'"', b'\r', 255];
    let server = nifi().await;
    Mock::given(path("/nifi-api/flowfile-queues/q/flowfiles/ff/content"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .mount(&server)
        .await;
    let output = with_token(
        &server,
        &["flow-file-queues", "download-flow-file-content", "q", "ff"],
    )
    .output()
    .unwrap();
    assert_ok(&output);
    assert_eq!(output.stdout, bytes);
}

#[tokio::test]
async fn inline_json_response_is_printed() {
    let server = nifi().await;
    let snapshot = json!({ "flowContents": { "name": "x" } });
    Mock::given(path("/nifi-api/process-groups/pg/download"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&snapshot))
        .mount(&server)
        .await;
    let output = with_token(&server, &["process-groups", "export-process-group", "pg"])
        .output()
        .unwrap();
    assert_ok(&output);
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(printed, snapshot);
}

#[tokio::test]
async fn text_response_of_a_post_is_printed() {
    let server = nifi().await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/versions/active-requests"))
        .respond_with(ResponseTemplate::new(200).set_body_string("req-1"))
        .mount(&server)
        .await;
    let output = with_token(
        &server,
        &[
            "versions",
            "create-version-control-request",
            "--body",
            r#"{"processGroupId":"pg"}"#,
        ],
    )
    .output()
    .unwrap();
    assert_ok(&output);
    assert_eq!(stdout(&output), "req-1\n");
}

// ── Token cache ────────────────────────────────────────────────────────────

#[tokio::test]
async fn cached_token_is_reused_for_same_url_and_user() {
    let server = nifi().await;
    let token = jwt("admin");
    mount_login(&server, &token).await;
    let home = tempfile::tempdir().unwrap();
    let config = password_config(home.path(), &server.uri(), "");
    login(home.path(), &config);
    assert_eq!(logins(&server).await, 1);

    // A trailing slash does not make it a different server.
    let output = nifictl_in(home.path())
        .arg("--config")
        .arg(&config)
        .args(["--url", &format!("{}/", server.uri()), "status"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(logins(&server).await, 1, "must not log in again");
}

#[tokio::test]
async fn cached_token_is_never_sent_to_another_url() {
    let home = tempfile::tempdir().unwrap();
    let first = nifi().await;
    let first_token = jwt("first");
    mount_login(&first, &first_token).await;
    let config = password_config(home.path(), &first.uri(), "");
    login(home.path(), &config);

    let second = nifi().await;
    let second_token = jwt("second");
    mount_login(&second, &second_token).await;
    let output = nifictl_in(home.path())
        .env("NIFI_PASSWORD", "pw")
        .arg("--config")
        .arg(&config)
        .args(["--url", &second.uri(), "--username", "admin", "status"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert!(
        !saw_token(&second, &first_token).await,
        "token for the first server leaked to the second"
    );
    assert_eq!(logins(&second).await, 1);
}

/// The credentials of a context belong to the URL of that context.
#[tokio::test]
async fn context_credentials_are_never_sent_to_another_url() {
    let auths = [
        "type = \"password\"\nusername = \"admin\"\npassword_env = \"CTX_SECRET\"",
        "type = \"token\"\ntoken_env = \"CTX_SECRET\"",
    ];
    for auth in auths {
        for by_flag in [true, false] {
            let other = nifi().await;
            mount_login(&other, &jwt("admin")).await;
            let home = tempfile::tempdir().unwrap();
            let config = home.path().join("config.toml");
            std::fs::write(
                &config,
                format!(
                    "current_context = \"prod\"\n[[contexts]]\nname = \"prod\"\n\
                     url = \"https://prod.invalid\"\nproxied_entities_chain = \"<admin>\"\n\
                     [contexts.auth]\n{auth}\n"
                ),
            )
            .unwrap();
            let run = |token: Option<&str>| {
                let mut cmd = nifictl_in(home.path());
                cmd.env("CTX_SECRET", "secret").arg("--config").arg(&config);
                if by_flag {
                    cmd.args(["--url", &other.uri()]);
                } else {
                    cmd.env("NIFI_URL", other.uri());
                }
                if let Some(token) = token {
                    cmd.env("NIFI_TOKEN", token);
                }
                cmd.args(["flow", "get-about-info"]).output().unwrap()
            };

            let output = run(None);
            assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
            let message = stderr(&output);
            assert!(message.contains("prod"), "{message}");
            assert!(message.contains("https://prod.invalid"), "{message}");
            assert!(other.received_requests().await.unwrap().is_empty());

            // Credentials given for this call are fine.
            assert_ok(&run(Some("other-token")));
            assert!(saw_token(&other, "other-token").await);
            let requests = other.received_requests().await.unwrap();
            assert!(
                requests
                    .iter()
                    .all(|r| !r.headers.contains_key("x-proxiedentitieschain")),
                "the identity of the context leaked"
            );
        }
    }
}

#[tokio::test]
async fn cached_token_is_never_used_for_another_user() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    let config = password_config(home.path(), &server.uri(), "");
    login(home.path(), &config);

    let output = nifictl_in(home.path())
        .env("NIFI_PASSWORD", "pw")
        .arg("--config")
        .arg(&config)
        .args(["--username", "bob", "status"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(logins(&server).await, 2, "bob must log in as bob");
}

#[tokio::test]
async fn token_file_from_an_older_version_is_a_cache_miss() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    let old = jwt("old");
    mount_login(&server, &jwt("new")).await;
    let config = password_config(home.path(), &server.uri(), "");
    let tokens = home.path().join(".nifictl/tokens");
    std::fs::create_dir_all(&tokens).unwrap();
    std::fs::write(tokens.join("ctx"), &old).unwrap();

    let output = nifictl_in(home.path())
        .env("NIFI_PASSWORD", "pw")
        .arg("--config")
        .arg(&config)
        .args(["--username", "admin", "status"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert!(!saw_token(&server, &old).await);
    assert_eq!(logins(&server).await, 1);
}

#[tokio::test]
async fn rejected_cached_token_falls_back_to_login() {
    let home = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let revoked = jwt("revoked");
    let fresh = jwt("fresh");
    // The first login hands out a token that works once and is then revoked.
    Mock::given(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(201).set_body_string(&revoked))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path("/nifi-api/flow/about"))
        .and(header(
            "authorization",
            format!("Bearer {revoked}").as_str(),
        ))
        .respond_with(about())
        .up_to_n_times(1)
        .mount(&server)
        .await;
    mount_login(&server, &fresh).await;
    Mock::given(path("/nifi-api/flow/about"))
        .and(header("authorization", format!("Bearer {fresh}").as_str()))
        .respond_with(about())
        .mount(&server)
        .await;
    Mock::given(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(401).set_body_string("revoked"))
        .with_priority(10)
        .mount(&server)
        .await;
    let config = password_config(home.path(), &server.uri(), "");
    login(home.path(), &config);

    let status = |password: Option<&str>| {
        let mut cmd = nifictl_in(home.path());
        cmd.arg("--config")
            .arg(&config)
            .args(["--username", "admin", "status"]);
        if let Some(password) = password {
            cmd.env("NIFI_PASSWORD", password);
        }
        cmd.stdin(Stdio::null()).output().unwrap()
    };

    // Without a password the original 401 is reported, not a prompt error.
    let output = status(None);
    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    assert!(stderr(&output).contains("run 'nifictl login'"));

    assert_ok(&status(Some("pw")));
    assert!(saw_token(&server, &fresh).await);
}

// ── Auth precedence ────────────────────────────────────────────────────────

async fn login_body(server: &MockServer) -> String {
    let requests = server.received_requests().await.unwrap();
    let request = requests
        .iter()
        .find(|r| r.url.path() == "/nifi-api/access/token")
        .expect("no login request");
    String::from_utf8_lossy(&request.body).into_owned()
}

#[tokio::test]
async fn password_from_env_is_used_with_the_context_username() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    let config = password_config(home.path(), &server.uri(), "");
    let output = nifictl_in(home.path())
        .env("NIFI_PASSWORD", "from-env")
        .arg("--config")
        .arg(&config)
        .arg("status")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(
        login_body(&server).await,
        "username=admin&password=from-env"
    );
}

#[tokio::test]
async fn password_flag_beats_the_context_password() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    let config = password_config(home.path(), &server.uri(), "password_env = \"CTX_PW\"");
    let output = nifictl_in(home.path())
        .env("CTX_PW", "from-context")
        .env("NIFI_PASSWORD", "from-env")
        .env("NIFI_TOKEN", "from-env")
        .arg("--config")
        .arg(&config)
        .args(["--password", "from-flag", "status"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(
        login_body(&server).await,
        "username=admin&password=from-flag"
    );
}

#[tokio::test]
async fn username_and_password_flags_beat_the_token_env_var() {
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    let output = nifictl()
        .env("NIFI_TOKEN", "env-token")
        .args(["--url", &server.uri()])
        .args(["--username", "admin", "--password", "pw", "status"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(logins(&server).await, 1);
    assert!(!saw_token(&server, "env-token").await);
}

#[tokio::test]
async fn empty_password_env_var_counts_as_unset() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    let config = password_config(home.path(), &server.uri(), "password_env = \"CTX_PW\"");
    let output = nifictl_in(home.path())
        .env("CTX_PW", "from-context")
        .env("NIFI_PASSWORD", "")
        .env("NIFI_TOKEN", "")
        .env("NIFI_USERNAME", "")
        .arg("--config")
        .arg(&config)
        .arg("status")
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(
        login_body(&server).await,
        "username=admin&password=from-context"
    );
}

#[tokio::test]
async fn cached_token_works_without_the_context_password_env() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    let config = password_config(home.path(), &server.uri(), "password_env = \"CTX_PW\"");
    let run = |command: &str, password: Option<&str>| {
        let mut cmd = nifictl_in(home.path());
        cmd.arg("--config").arg(&config).arg(command);
        cmd.env_remove("CTX_PW");
        if let Some(password) = password {
            cmd.env("CTX_PW", password);
        }
        cmd.output().unwrap()
    };
    assert_ok(&run("login", Some("pw")));
    assert_ok(&run("status", None));
    assert_eq!(logins(&server).await, 1);
}

// ── login, logout and delete-context ───────────────────────────────────────

#[tokio::test]
async fn login_with_a_token_says_nothing_was_cached() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    let output = nifictl_in(home.path())
        .env("NIFI_TOKEN", jwt("x"))
        .args(["--url", &server.uri(), "login"])
        .output()
        .unwrap();
    assert_ok(&output);
    let err = stderr(&output);
    assert!(err.contains("nothing was cached"), "{err}");
    assert!(!err.contains("token cached"), "{err}");
    assert!(!home.path().join(".nifictl").exists());
}

#[tokio::test]
async fn delete_context_removes_its_cached_token() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    let config = password_config(home.path(), &server.uri(), "");
    login(home.path(), &config);
    let token_file = home.path().join(".nifictl/tokens/ctx");
    assert!(token_file.exists());

    let output = nifictl_in(home.path())
        .arg("--config")
        .arg(&config)
        .args(["config", "delete-context", "ctx"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert!(!token_file.exists());
}

#[tokio::test]
async fn logout_revokes_the_token() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    let token = jwt("admin");
    mount_login(&server, &token).await;
    Mock::given(method("DELETE"))
        .and(path("/nifi-api/access/logout"))
        .and(header("authorization", format!("Bearer {token}").as_str()))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let config = password_config(home.path(), &server.uri(), "");
    login(home.path(), &config);

    let output = nifictl_in(home.path())
        .arg("--config")
        .arg(&config)
        .arg("logout")
        .output()
        .unwrap();

    assert_ok(&output);
    assert!(stderr(&output).contains("revoked"), "{}", stderr(&output));
    assert!(!home.path().join(".nifictl/tokens/ctx").exists());
}

#[tokio::test]
async fn logout_deletes_the_token_even_if_the_server_fails() {
    let home = tempfile::tempdir().unwrap();
    let server = nifi().await;
    mount_login(&server, &jwt("admin")).await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let config = password_config(home.path(), &server.uri(), "");
    login(home.path(), &config);

    let output = nifictl_in(home.path())
        .arg("--config")
        .arg(&config)
        .arg("logout")
        .output()
        .unwrap();

    assert_ok(&output);
    let err = stderr(&output);
    assert!(err.contains("warning: the server did not revoke"), "{err}");
    assert!(!home.path().join(".nifictl/tokens/ctx").exists());
}

#[tokio::test]
async fn environment_for_another_server_does_not_reach_a_named_context() {
    let home = tempfile::tempdir().unwrap();
    let (staging, prod) = (nifi().await, nifi().await);
    mount_login(&staging, &jwt("admin")).await;
    let config = password_config(
        home.path(),
        &staging.uri(),
        "password_env = \"STAGING_PASSWORD\"",
    );

    let output = nifictl_in(home.path())
        .env("NIFI_URL", prod.uri())
        .env("NIFI_TOKEN", "prod-token")
        .env("NIFI_USERNAME", "prod-user")
        .env("NIFI_PASSWORD", "prod-password")
        .env("STAGING_PASSWORD", "staging-password")
        .arg("--config")
        .arg(&config)
        .args(["--context", "ctx", "status"])
        .output()
        .unwrap();

    assert_ok(&output);
    assert!(prod.received_requests().await.unwrap().is_empty());
    assert!(!saw_token(&staging, "prod-token").await);
    let requests = staging.received_requests().await.unwrap();
    let login = requests.iter().find(|r| r.url.path().ends_with("/token"));
    assert_eq!(
        String::from_utf8_lossy(&login.unwrap().body),
        "username=admin&password=staging-password"
    );
}

// ── Hostile input ──────────────────────────────────────────────────────────

/// An empty `HOME` stands for a missing one. Without `HOME`, the real home
/// directory of the developer would be used.
#[tokio::test]
async fn a_config_in_the_current_directory_is_never_used() {
    let cwd = tempfile::tempdir().unwrap();
    let server = nifi().await;
    std::fs::create_dir(cwd.path().join(".nifictl")).unwrap();
    let config = password_config(cwd.path(), &server.uri(), "");
    std::fs::copy(config, cwd.path().join(".nifictl/config.toml")).unwrap();

    let output = nifictl_in(Path::new(""))
        .current_dir(cwd.path())
        .env("NIFI_PASSWORD", "secret")
        .arg("status")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn environment_credentials_work_without_a_home_directory() {
    let server = nifi().await;
    let output = nifictl_in(Path::new(""))
        .env("NIFI_TOKEN", jwt("x"))
        .args(["--url", &server.uri(), "status"])
        .output()
        .unwrap();
    assert_ok(&output);
}

#[tokio::test]
async fn escape_sequences_in_errors_are_not_printed() {
    let server = nifi().await;
    Mock::given(path("/nifi-api/processors/x"))
        .respond_with(ResponseTemplate::new(404).set_body_string("\u{1b}]0;title\u{7}gone"))
        .mount(&server)
        .await;
    let output = nifictl()
        .env("NIFI_TOKEN", jwt("x"))
        .env("RUST_LOG", "off")
        .args(["--url", &server.uri(), "processors", "get-processor", "x"])
        .output()
        .unwrap();
    let err = stderr(&output);
    assert!(err.contains("gone") && !err.contains('\u{1b}'), "{err:?}");
}

#[test]
fn config_parse_errors_do_not_quote_the_line() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config.toml");
    std::fs::write(&config, "[[contexts]]\npassword = \"hunter2\n").unwrap();
    for args in [&["status"][..], &["config", "use-context", "x"]] {
        let output = nifictl()
            .arg("--config")
            .arg(&config)
            .args(args)
            .output()
            .unwrap();
        let err = stderr(&output);
        assert_eq!(output.status.code(), Some(2), "{err}");
        assert!(err.contains("line 2") && !err.contains("hunter2"), "{err}");
    }
}

#[tokio::test]
async fn wrong_password_gets_a_hint() {
    let server = nifi().await;
    Mock::given(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(400).set_body_string("bad credentials"))
        .mount(&server)
        .await;
    let output = nifictl()
        .args(["--url", &server.uri()])
        .args(["--username", "admin", "--password", "no", "login"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("hint: check the username and password"),
        "{}",
        stderr(&output)
    );
}

// ── Config lookup ──────────────────────────────────────────────────────────

#[test]
fn missing_explicit_config_file_is_an_error() {
    let run = |cmd: &mut Command| {
        let output = cmd
            .args([
                "--url",
                "http://127.0.0.1:1",
                "--dry-run",
                "ops",
                "start-pg",
                "pg",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            stderr(&output).contains("config file not found: /no/such.toml"),
            "{}",
            stderr(&output)
        );
    };
    run(nifictl().args(["--config", "/no/such.toml"]));
    run(nifictl().env("NIFICTL_CONFIG", "/no/such.toml"));
}

#[test]
fn context_flag_without_a_config_file_is_an_error() {
    let output = nifictl()
        .args(["--context", "prod", "--url", "http://127.0.0.1:1"])
        .args(["--dry-run", "ops", "start-pg", "pg"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let err = stderr(&output);
    assert!(err.contains("context 'prod' not found"), "{err}");
}

#[test]
fn unreadable_ca_certificate_names_the_setting_and_path() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        "current_context = \"c\"\n[[contexts]]\nname = \"c\"\nurl = \"http://127.0.0.1:1\"\n\
         ca_cert_path = \"/no/such/ca.pem\"\n[contexts.auth]\ntype = \"token\"\ntoken_env = \"T\"\n",
    )
    .unwrap();
    let output = nifictl()
        .env("T", "t")
        .arg("--config")
        .arg(&config)
        .arg("status")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let err = stderr(&output);
    assert!(err.contains("ca_cert_path '/no/such/ca.pem'"), "{err}");
}

#[cfg(unix)]
#[test]
fn loose_mtls_key_is_reported_even_if_the_config_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("identity.pem");
    let config = dir.path().join("config.toml");
    std::fs::write(&key, "x").unwrap();
    std::fs::write(
        &config,
        format!(
            "[[contexts]]\nname = \"c\"\nurl = \"https://nifi\"\n[contexts.auth]\n\
             type = \"mtls\"\nclient_identity_path = \"{}\"\n",
            key.display()
        ),
    )
    .unwrap();
    for (file, mode) in [(&key, 0o644), (&config, 0o600)] {
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let output = nifictl()
        .arg("--config")
        .arg(&config)
        .args(["config", "contexts"])
        .output()
        .unwrap();
    assert_ok(&output);
    let err = stderr(&output);
    assert!(err.contains(&key.display().to_string()), "{err}");
    assert!(!err.contains(&config.display().to_string()), "{err}");
}

// ── --wait ─────────────────────────────────────────────────────────────────

/// Requests other than the version probe.
async fn other_requests(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() != "/nifi-api/flow/about")
        .count()
}

#[tokio::test]
async fn unsupported_wait_is_refused_before_the_write() {
    let server = nifi().await;
    let output = with_token(
        &server,
        &["--yes", "--wait", "funnels", "remove-funnel", "f"],
    )
    .output()
    .unwrap();
    assert!(!output.status.success());
    assert!(stderr(&output).contains("--wait is not supported on this command"));
    assert_eq!(other_requests(&server).await, 0);
}

#[tokio::test]
async fn invalid_wait_timeout_is_refused_before_the_write() {
    let server = nifi().await;
    for command in [
        &["ops", "start-pg", "pg"][..],
        &[
            "processors",
            "update-run-status",
            "p",
            "--body",
            r#"{"state":"RUNNING"}"#,
        ],
    ] {
        let output = with_token(&server, &["--wait", "--wait-timeout", "soon"])
            .args(command)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(stderr(&output).contains("invalid --wait-timeout 'soon'"));
    }
    assert_eq!(other_requests(&server).await, 0);
}

#[tokio::test]
async fn wait_works_with_a_body_from_stdin() {
    let server = nifi().await;
    Mock::given(method("PUT"))
        .and(path("/nifi-api/processors/p/run-status"))
        .and(body_partial_json(json!({ "state": "RUNNING" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/processors/p"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "component": { "state": "RUNNING" } })),
        )
        .mount(&server)
        .await;
    let output = run_with_stdin(
        with_token(&server, &["--wait", "processors", "update-run-status", "p"]),
        r#"{"state":"RUNNING"}"#,
    );
    assert_ok(&output);
}

// ── --dry-run ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn dry_run_of_a_get_sends_nothing() {
    let server = nifi().await;
    let output = nifictl()
        .args(["--url", &server.uri(), "--dry-run"])
        .args(["flow", "search-cluster", "--q", "abc"])
        .output()
        .unwrap();
    assert_ok(&output);
    let expected = format!(
        "GET {}/nifi-api/flow/cluster/search-results?q=abc",
        server.uri()
    );
    assert!(stdout(&output).contains(&expected), "{}", stdout(&output));
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

#[test]
fn dry_run_shows_percent_encoded_paths() {
    let run = |args: &[&str]| {
        let output = nifictl()
            .args(["--url", "http://n", "--dry-run"])
            .args(args)
            .output()
            .unwrap();
        assert_ok(&output);
        stdout(&output) + &stderr(&output)
    };
    assert!(run(&["funnels", "remove-funnel", "a/b c"]).contains("/funnels/a%2Fb%20c"));
    assert!(run(&["ops", "stop-pg", "a/b"]).contains("/process-groups/a%2Fb"));
    assert!(run(&["flow", "export", "a/b"]).contains("/process-groups/a%2Fb/download"));
    // The policy resource is itself a path, so its slashes stay.
    let policy = ["policies", "get-access-policy-for-resource", "read"];
    assert!(
        run(&[&policy[..], &["process-groups/ro ot"]].concat())
            .contains("/policies/read/process-groups/ro%20ot")
    );
}

/// The URL of a dry run is the one that a real call uses.
#[tokio::test]
async fn dry_run_shows_the_url_of_the_real_request() {
    let server = nifi().await;
    let id = "a;b/c %?#\\é";
    let args = ["processors", "get-processor", id];
    with_token(&server, &args).output().unwrap();
    let requests = server.received_requests().await.unwrap();
    let sent = requests.last().unwrap().url.path().to_string();
    assert!(sent.contains("a%3Bb"), "{sent}");

    let output = with_token(&server, &[&["--dry-run"], &args[..]].concat())
        .output()
        .unwrap();
    let shown = stdout(&output);
    assert!(
        shown.contains(&format!("{sent}\n")),
        "{sent} is not in {shown}"
    );
}

/// A real call refuses such an ID, because it would change the path.
#[test]
fn dry_run_refuses_dot_segments() {
    for args in [
        &["processors", "get-processor", ".."][..],
        &[
            "policies",
            "get-access-policy-for-resource",
            "read",
            "a/../b",
        ],
        &["ops", "stop-pg", ".."],
        &["flow", "export", "."],
        &["flow", "replace", "..", "Cargo.toml"],
    ] {
        let output = nifictl()
            .args(["--url", "http://n", "--dry-run"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    }
}

#[test]
fn dry_run_fills_in_camel_case_path_parameters() {
    let output = nifictl()
        .args(["--url", "https://nifi", "--dry-run", "parameter-contexts"])
        .args(["get-parameter-context-update", "ctx-1", "req-1"])
        .output()
        .unwrap();
    assert_ok(&output);
    let printed = stdout(&output);
    assert!(
        printed.contains("/parameter-contexts/ctx-1/update-requests/req-1"),
        "{printed}"
    );
}

#[test]
fn dry_run_wait_line_follows_the_block_on_stdout() {
    let run = |args: &[&str]| {
        let output = nifictl()
            .args(["--url", "http://n", "--dry-run", "--wait"])
            .args(args)
            .output()
            .unwrap();
        assert_ok(&output);
        stdout(&output)
    };
    let body = r#"{"state":"RUNNING"}"#;
    let generated = run(&["processors", "update-run-status", "p", "--body", body]);
    assert!(
        generated.ends_with("  + would then wait for processor 'p' state=RUNNING (timeout=30s)\n"),
        "{generated}"
    );
    let ops = run(&["ops", "stop-pg", "pg"]);
    assert!(
        ops.ends_with("  + would then wait for process group 'pg' state=STOPPED (timeout=30s)\n"),
        "{ops}"
    );
}

// ── flow replace --stop-first ──────────────────────────────────────────────

fn replace(server: &MockServer, file: &Path) -> Output {
    with_token(
        server,
        &["--yes", "--wait-timeout", "5s", "flow", "replace"],
    )
    .arg("pg")
    .arg(file)
    .arg("--stop-first")
    .output()
    .unwrap()
}

/// Accept stop and start requests, and report one running component on the
/// first poll after the stop and none afterwards.
async fn mount_stoppable_group(server: &MockServer) {
    Mock::given(method("PUT"))
        .and(path("/nifi-api/flow/process-groups/pg"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "pg" })))
        .mount(server)
        .await;
    let group = |running: i32| {
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "pg", "revision": { "version": 1 }, "runningCount": running, "stoppedCount": 1
        }))
    };
    Mock::given(method("GET"))
        .and(path("/nifi-api/process-groups/pg"))
        .respond_with(group(1))
        .up_to_n_times(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/process-groups/pg"))
        .respond_with(group(0))
        .mount(server)
        .await;
}

#[tokio::test]
async fn replace_checks_the_snapshot_before_stopping() {
    let server = nifi().await;
    mount_stoppable_group(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "{ nope").unwrap();
    for file in [dir.path().join("missing.json"), bad] {
        assert!(!replace(&server, &file).status.success());
    }
    assert_eq!(other_requests(&server).await, 0);
}

#[tokio::test]
async fn replace_waits_for_the_group_to_stop() {
    let server = nifi().await;
    mount_stoppable_group(&server).await;
    Mock::given(method("PUT"))
        .and(path("/nifi-api/process-groups/pg/flow-contents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("flow.json");
    std::fs::write(&snapshot, "{}").unwrap();
    assert_ok(&replace(&server, &snapshot));

    let requests = server.received_requests().await.unwrap();
    let replace_at = requests
        .iter()
        .position(|r| r.url.path().ends_with("/flow-contents"))
        .unwrap();
    let polls = requests[..replace_at]
        .iter()
        .filter(|r| r.url.path() == "/nifi-api/process-groups/pg")
        .count();
    assert!(polls >= 2, "expected to poll until stopped, saw {polls}");
}

#[tokio::test]
async fn failed_replace_reports_the_stopped_group_and_keeps_the_exit_code() {
    let server = nifi().await;
    mount_stoppable_group(&server).await;
    Mock::given(method("PUT"))
        .and(path("/nifi-api/process-groups/pg/flow-contents"))
        .respond_with(ResponseTemplate::new(409).set_body_string("busy"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("flow.json");
    std::fs::write(&snapshot, "{}").unwrap();
    let output = replace(&server, &snapshot);
    assert_eq!(output.status.code(), Some(7));
    let err = stderr(&output);
    assert!(err.contains("process group 'pg' is still stopped"), "{err}");
    assert!(err.contains("busy"), "{err}");
}

// ── --version ──────────────────────────────────────────────────────────────

#[test]
fn version_lists_every_supported_nifi_version() {
    let output = nifictl().arg("--version").output().unwrap();
    let text = stdout(&output);
    for entry in std::fs::read_dir(nifi_openapi_gen_specs()).unwrap() {
        let version = entry.unwrap().file_name().into_string().unwrap();
        assert!(text.contains(&version), "missing {version} in: {text}");
    }
}

fn nifi_openapi_gen_specs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nifi-openapi-gen/specs")
}
