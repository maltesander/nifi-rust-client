mod common;

use common::{nifictl, nifictl_in};

#[test]
fn help_shows_resources() {
    let output = nifictl()
        .arg("--help")
        .output()
        .expect("failed to run nifictl");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "nifictl --help failed: {stdout}");
    assert!(stdout.contains("processors"), "help should list processors");
    assert!(stdout.contains("flow"), "help should list flow");
    assert!(stdout.contains("config"), "help should list config");
    assert!(
        stdout.contains("completions"),
        "help should list completions"
    );
    assert!(stdout.contains("login"), "help should list login");
    assert!(stdout.contains("status"), "help should list status");
}

#[test]
fn completions_bash() {
    let output = nifictl()
        .args(["completions", "bash"])
        .output()
        .expect("failed");
    assert!(output.status.success(), "completions failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("nifictl"),
        "completions should reference nifictl"
    );
}

#[test]
fn password_is_hidden_from_help() {
    let output = nifictl()
        .arg("--help")
        .output()
        .expect("run nifictl --help");
    assert!(output.status.success(), "nifictl --help exited non-zero");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        !help.contains("--password"),
        "--password should be hidden from help; help contained:\n{help}"
    );
}

/// `--password` must print the visibility warning. `--dry-run` keeps the
/// command from connecting.
#[test]
fn password_flag_triggers_visibility_warning() {
    let output = nifictl()
        .env_remove("NIFI_PASSWORD")
        .args([
            "--url",
            "http://127.0.0.1:1", // unreachable, nothing connects here
            "--username",
            "admin",
            "--password",
            "shh",
            "--dry-run",
            "ops",
            "stop-pg",
            "pg-1",
            "--yes",
        ])
        .output()
        .expect("run nifictl");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--password is visible"),
        "expected visibility warning on stderr; got:\n{stderr}"
    );
}

#[test]
fn token_is_hidden_from_help() {
    let output = nifictl()
        .arg("--help")
        .output()
        .expect("run nifictl --help");
    assert!(output.status.success(), "nifictl --help exited non-zero");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        !help.contains("--token"),
        "--token should be hidden from help; help contained:\n{help}"
    );
}

/// `--token` must print the visibility warning. The command then fails,
/// because the URL is unreachable.
#[test]
fn token_flag_triggers_visibility_warning() {
    let output = nifictl()
        .env_remove("NIFI_TOKEN")
        .args([
            "--url",
            "http://127.0.0.1:1", // unreachable, nothing connects here
            "--token",
            "shh",
            "status",
        ])
        .output()
        .expect("run nifictl");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--token is visible"),
        "expected visibility warning on stderr; got:\n{stderr}"
    );
}

/// A token from `NIFI_TOKEN` is not visible to others, so there is no warning.
#[test]
fn token_env_does_not_trigger_visibility_warning() {
    let output = nifictl()
        .env("NIFI_TOKEN", "shh")
        .args([
            "--url",
            "http://127.0.0.1:1",
            "--dry-run",
            "ops",
            "stop-pg",
            "pg-1",
            "--yes",
        ])
        .output()
        .expect("run nifictl");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("--token is visible"),
        "env var should not trigger warning; got:\n{stderr}"
    );
}

/// A password from `NIFI_PASSWORD` is not visible to others, so there is no
/// warning.
#[test]
fn password_env_does_not_trigger_visibility_warning() {
    let output = nifictl()
        .env("NIFI_PASSWORD", "shh")
        .args([
            "--url",
            "http://127.0.0.1:1",
            "--username",
            "admin",
            "--dry-run",
            "ops",
            "stop-pg",
            "pg-1",
            "--yes",
        ])
        .output()
        .expect("run nifictl");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("--password is visible"),
        "env var should not trigger warning; got:\n{stderr}"
    );
}

#[test]
fn completions_fish() {
    let output = nifictl()
        .args(["completions", "fish"])
        .output()
        .expect("failed");
    assert!(output.status.success());
}

#[test]
fn completions_zsh() {
    let output = nifictl()
        .args(["completions", "zsh"])
        .output()
        .expect("failed");
    assert!(output.status.success());
}

#[test]
fn config_view_no_file() {
    let output = nifictl()
        .args(["--config", "/nonexistent/path.toml", "config", "view"])
        .output()
        .expect("failed");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("No config file found"));
}

#[test]
fn config_view_with_file() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        r#"
current_context = "test"

[[contexts]]
name = "test"
url = "https://localhost:8443"

[contexts.auth]
type = "password"
username = "admin"
password_env = "TEST_PW"
"#,
    )
    .unwrap();

    let output = nifictl()
        .args(["--config", &config_path.to_string_lossy(), "config", "view"])
        .output()
        .expect("failed");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("test"));
}

#[test]
fn config_contexts_list() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        r#"
current_context = "dev"

[[contexts]]
name = "dev"
url = "https://localhost:8443"

[contexts.auth]
type = "password"
username = "admin"
password_env = "PW"

[[contexts]]
name = "prod"
url = "https://nifi-prod:8443"

[contexts.auth]
type = "token"
token_env = "JWT"
"#,
    )
    .unwrap();

    let output = nifictl()
        .args([
            "--config",
            &config_path.to_string_lossy(),
            "config",
            "contexts",
        ])
        .output()
        .expect("failed");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("dev"));
    assert!(stdout.contains("prod"));
}

#[test]
fn processors_help_shows_subcommands() {
    let output = nifictl()
        .args(["processors", "--help"])
        .output()
        .expect("failed");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("get"), "should have get command");
    assert!(stdout.contains("delete"), "should have delete command");
}

/// `--dry-run` with `--url` pointed at localhost:1 (closed port) must still
/// exit 0 and NOT attempt any HTTP call. If the command tried to connect,
/// it would fail with a connection error.
#[test]
fn dry_run_on_ops_stop_pg_does_not_connect() {
    let output = nifictl()
        .args([
            "--url",
            "http://localhost:1",
            "--username",
            "admin",
            "--password",
            "x",
            "--dry-run",
            "ops",
            "stop-pg",
            "pg-1",
        ])
        .output()
        .expect("failed to run nifictl");
    assert!(
        output.status.success(),
        "dry-run should exit 0; stderr={}",
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("DRY RUN, would send:"),
        "stdout should contain dry-run preamble: {stdout}"
    );
    assert!(
        stdout.contains("PUT http://localhost:1/nifi-api/flow/process-groups/pg-1"),
        "stdout should contain the target URL: {stdout}"
    );
    assert!(
        stdout.contains("\"state\": \"STOPPED\""),
        "stdout should show STOPPED body: {stdout}"
    );
}

/// `--help` must list every generated resource at the top level.
#[test]
fn help_lists_all_generated_resources() {
    let output = nifictl()
        .arg("--help")
        .output()
        .expect("failed to run nifictl");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for resource in [
        "access",
        "authentication",
        "connections",
        "connectors",
        "controller",
        "controller-services",
        "counters",
        "data-transfer",
        "flow",
        "flow-file-queues",
        "funnels",
        "input-ports",
        "labels",
        "output-ports",
        "parameter-contexts",
        "parameter-providers",
        "policies",
        "process-groups",
        "processors",
        "provenance",
        "provenance-events",
        "remote-process-groups",
        "reporting-tasks",
        "resources",
        "site-to-site",
        "snippets",
        "system-diagnostics",
        "tenants",
        "versions",
    ] {
        // Whole-word match anchored on clap's subcommand-listing format
        // ("  <name>  <description>"). Substring matching would falsely
        // pass on e.g. "system" if `system-diagnostics` were the only
        // listed variant.
        let found = stdout
            .lines()
            .any(|l| l.trim_start().starts_with(&format!("{resource} ")));
        assert!(
            found,
            "top-level help missing whole-word '{resource}': {stdout}"
        );
    }
}

/// Deprecated resource names keep working, but `--help` must not show them.
#[test]
fn deprecated_snake_names_not_in_help() {
    let output = nifictl()
        .arg("--help")
        .output()
        .expect("failed to run nifictl");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for old in [
        "controller_services",
        "datatransfer",
        "flowfilequeues",
        "inputports",
        "outputports",
        "parametercontexts",
        "parameterproviders",
        "processgroups",
        "provenanceevents",
        "remoteprocessgroups",
        "reportingtasks",
        "sitetosite",
        "systemdiagnostics",
    ] {
        let leaked = stdout
            .lines()
            .any(|l| l.trim_start().starts_with(&format!("{old} ")));
        assert!(
            !leaked,
            "top-level help leaked deprecated name '{old}': {stdout}"
        );
    }
}

/// The canonical kebab-case name parses.
#[test]
fn kebab_canonical_name_parses() {
    let output = nifictl()
        .args(["controller-services", "--help"])
        .output()
        .expect("failed to run nifictl");
    assert!(
        output.status.success(),
        "expected `controller-services --help` to exit 0; status={:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The deprecated snake_case alias still parses.
#[test]
fn snake_alias_still_works() {
    let output = nifictl()
        .args(["controller_services", "--help"])
        .output()
        .expect("failed to run nifictl");
    assert!(
        output.status.success(),
        "expected `controller_services --help` (alias) to exit 0; status={:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `ops stop-pg` without `--yes` in non-TTY must refuse with a clear error.
#[test]
fn ops_stop_pg_without_yes_in_non_tty_refuses() {
    let output = nifictl()
        .args([
            "--url",
            "http://localhost:1",
            "--username",
            "admin",
            "--password",
            "x",
            "ops",
            "stop-pg",
            "pg-1",
        ])
        .output()
        .expect("failed to run nifictl");
    assert!(
        !output.status.success(),
        "expected non-zero exit; stdout={}",
        String::from_utf8_lossy(&output.stdout),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("refusing to run destructive command without --yes"),
        "stderr should contain refusal message: {stderr}"
    );
}

/// `flow export --dry-run` must print the GET URL and exit 0 without
/// hitting the server.
#[test]
fn dry_run_on_flow_export_does_not_connect() {
    let output = nifictl()
        .args([
            "--url",
            "http://localhost:1",
            "--username",
            "admin",
            "--password",
            "x",
            "--dry-run",
            "flow",
            "export",
            "pg-1",
        ])
        .output()
        .expect("failed to run nifictl");
    assert!(
        output.status.success(),
        "dry-run should exit 0; stderr={}",
        String::from_utf8_lossy(&output.stderr),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("DRY RUN"),
        "stderr should contain dry-run preamble: {stderr}"
    );
    assert!(
        stderr.contains("GET http://localhost:1/nifi-api/process-groups/pg-1/download"),
        "stderr should contain the target URL: {stderr}"
    );
}

/// `flow export --include-component-state --dry-run` must add the
/// `includeComponentState=true` query param to the previewed URL.
#[test]
fn dry_run_on_flow_export_includes_component_state_query() {
    let output = nifictl()
        .args([
            "--url",
            "http://localhost:1",
            "--username",
            "admin",
            "--password",
            "x",
            "--dry-run",
            "flow",
            "export",
            "pg-1",
            "--include-component-state",
        ])
        .output()
        .expect("failed to run nifictl");
    assert!(
        output.status.success(),
        "dry-run should exit 0; stderr={}",
        String::from_utf8_lossy(&output.stderr),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("includeComponentState=true"),
        "stderr should contain the includeComponentState query param: {stderr}"
    );
}

/// `flow replace` without `--yes` in non-TTY must refuse with a clear
/// error, without creating the snapshot file or touching the server.
#[test]
fn flow_replace_without_yes_in_non_tty_refuses() {
    let output = nifictl()
        .args([
            "--url",
            "http://localhost:1",
            "--username",
            "admin",
            "--password",
            "x",
            "flow",
            "replace",
            "pg-1",
            "/tmp/file-does-not-matter-confirm-fires-first.json",
        ])
        .output()
        .expect("failed to run nifictl");
    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("refusing to run destructive command without --yes"),
        "stderr should contain refusal message: {stderr}"
    );
}

/// `flow replace --dry-run --stop-first` must print stop + GET + PUT + start
/// in order and exit 0 without hitting the server.
#[test]
fn dry_run_on_flow_replace_stop_first_prints_all_four_requests() {
    let output = nifictl()
        .args([
            "--url",
            "http://localhost:1",
            "--username",
            "admin",
            "--password",
            "x",
            "--dry-run",
            "--yes",
            "flow",
            "replace",
            "pg-1",
            "/tmp/no-read-in-dry-run.json",
            "--stop-first",
        ])
        .output()
        .expect("failed to run nifictl");
    assert!(
        output.status.success(),
        "dry-run should exit 0; stderr={}",
        String::from_utf8_lossy(&output.stderr),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stop_idx = stderr
        .find("\"state\": \"STOPPED\"")
        .expect("should contain STOPPED body");
    let get_idx = stderr
        .find("GET http://localhost:1/nifi-api/process-groups/pg-1")
        .expect("should contain GET line");
    let put_idx = stderr
        .find("PUT http://localhost:1/nifi-api/process-groups/pg-1/flow-contents")
        .expect("should contain PUT replace");
    let start_idx = stderr
        .find("\"state\": \"RUNNING\"")
        .expect("should contain RUNNING body");
    assert!(
        stop_idx < get_idx && get_idx < put_idx && put_idx < start_idx,
        "expected order stop \u{2192} get \u{2192} put \u{2192} start; stderr={stderr}"
    );
}

/// `login` without any password source and without a terminal must fail with
/// a clear error instead of waiting for input.
#[test]
fn login_password_auth_non_tty_no_password_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        r#"
current_context = "dev"

[[contexts]]
name = "dev"
url = "http://localhost:1"

[contexts.auth]
type = "password"
username = "admin"
"#,
    )
    .unwrap();

    let output = nifictl()
        .args(["--config", &config_path.to_string_lossy(), "login"])
        // Unset NIFI_PASSWORD so resolve_password_input's env fallback returns None.
        .env_remove("NIFI_PASSWORD")
        .output()
        .expect("failed to run nifictl");

    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no password available and stdin is not a TTY"),
        "stderr should mention non-TTY: {stderr}"
    );
    assert!(
        stderr.contains("set NIFI_PASSWORD or pass --password"),
        "stderr should include hint: {stderr}"
    );
}

/// A context that names a `password_env` variable must report that variable
/// when it is missing, and must not prompt.
#[test]
fn login_with_missing_password_env_still_errors_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        r#"
current_context = "dev"

[[contexts]]
name = "dev"
url = "http://localhost:1"

[contexts.auth]
type = "password"
username = "admin"
password_env = "DEFINITELY_NOT_SET_PW"
"#,
    )
    .unwrap();

    let output = nifictl()
        .args(["--config", &config_path.to_string_lossy(), "login"])
        .env_remove("DEFINITELY_NOT_SET_PW")
        .output()
        .expect("failed to run nifictl");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("DEFINITELY_NOT_SET_PW"),
        "stderr should name the missing env var: {stderr}"
    );
}

/// `flow --help` should list the three porcelain verbs alongside the
/// generated flow subcommands.
#[test]
fn flow_help_lists_porcelain_and_generated() {
    let output = nifictl().args(["flow", "--help"]).output().expect("failed");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in ["export", "import", "replace", "get-about-info"] {
        assert!(
            stdout.contains(expected),
            "flow --help missing '{expected}': {stdout}"
        );
    }
}

/// 401 from the server must render the two-line error+hint rendering:
/// `error: ...\nhint: run 'nifictl login'`.
#[tokio::test]
async fn hint_fires_on_401() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock = MockServer::start().await;
    // /flow/about is the version probe. A 401 there becomes
    // NifiError::Unauthorized, which has the login hint.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(401).set_body_string("unauthenticated"))
        .mount(&mock)
        .await;

    // status uses an existing token (we provide --token). build_client's
    // token path calls detect_version() which hits GET /flow/about.
    let output = nifictl()
        .args(["--url", &mock.uri(), "--token", "dummy", "status"])
        .output()
        .expect("failed to run nifictl");

    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("error: "),
        "stderr should start with 'error: ': {stderr}"
    );
    assert!(
        stderr.contains("hint: run 'nifictl login'"),
        "stderr should include the login hint: {stderr}"
    );
}

/// Happy-path `nifictl login` with password auth: server returns a JWT,
/// command exits 0, stores the token under `$HOME/.nifictl/tokens/<ctx>`,
/// and prints the detected NiFi version on stderr.
#[tokio::test]
async fn login_happy_path_stores_token_and_reports_version() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(201).set_body_string("eyJhbGciOiJSUzI1NiJ9.jwt.sig"))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "about": { "title": "NiFi", "version": "2.9.0", "uri": "https://localhost/nifi-api",
                "contentViewerUrl": "", "timezone": "UTC", "buildTag": "", "buildRevision": "",
                "buildBranch": "", "buildTimestamp": "" }
        })))
        .mount(&mock)
        .await;

    // tempdir doubles as HOME so the token cache doesn't touch the real
    // filesystem, and holds the config file.
    let home = tempfile::tempdir().unwrap();
    let config_path = home.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            r#"
current_context = "mock"

[[contexts]]
name = "mock"
url = "{}"

[contexts.auth]
type = "password"
username = "admin"
password_env = "TEST_NIFI_PW"
"#,
            mock.uri(),
        ),
    )
    .unwrap();

    let output = nifictl_in(home.path())
        .args(["--config", &config_path.to_string_lossy(), "login"])
        .env("TEST_NIFI_PW", "pw")
        .output()
        .expect("failed to run nifictl");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "expected exit 0; stderr={stderr}");
    assert!(
        stderr.contains("Logged in to"),
        "stderr should confirm login: {stderr}"
    );
    assert!(
        stderr.contains("NiFi version: 2.9.0"),
        "stderr should report detected version: {stderr}"
    );

    // Token was cached to $HOME/.nifictl/tokens/mock.
    let token_path = home.path().join(".nifictl").join("tokens").join("mock");
    assert!(
        token_path.exists(),
        "token file should exist at {token_path:?}",
    );
    let entry: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&token_path).unwrap()).unwrap();
    assert_eq!(entry["token"], "eyJhbGciOiJSUzI1NiJ9.jwt.sig");
    assert_eq!(entry["username"], "admin");
    assert_eq!(entry["url"], mock.uri());
}

/// 403 from the server must render the forbidden hint directing the
/// operator at the `/users` admin page.
#[tokio::test]
async fn hint_fires_on_403() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(403).set_body_string("forbidden"))
        .mount(&mock)
        .await;

    let output = nifictl()
        .args(["--url", &mock.uri(), "--token", "dummy", "status"])
        .output()
        .expect("failed to run nifictl");

    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("error: "),
        "stderr should start with 'error: ': {stderr}"
    );
    assert!(
        stderr.contains("hint: user lacks the required NiFi policy"),
        "stderr should include the forbidden hint: {stderr}"
    );
}

/// 404 from a resource-get command must render the not-found hint
/// suggesting `list` / `status` as next steps.
#[tokio::test]
async fn hint_fires_on_404() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock = MockServer::start().await;
    // Version detection must succeed, so that the 404 comes from the
    // resource request.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "about": { "title": "NiFi", "version": "2.9.0", "uri": "https://localhost/nifi-api",
                "contentViewerUrl": "", "timezone": "UTC", "buildTag": "", "buildRevision": "",
                "buildBranch": "", "buildTimestamp": "" }
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/processors/does-not-exist"))
        .respond_with(ResponseTemplate::new(404).set_body_string("not found"))
        .mount(&mock)
        .await;

    let output = nifictl()
        .args([
            "--url",
            &mock.uri(),
            "--token",
            "dummy",
            "processors",
            "get-processor",
            "does-not-exist",
        ])
        .output()
        .expect("failed to run nifictl");

    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("error: "),
        "stderr should start with 'error: ': {stderr}"
    );
    assert!(
        stderr.contains(
            "hint: verify the id; use 'nifictl <resource> --help' to find list-style verbs"
        ),
        "stderr should include the not-found hint: {stderr}"
    );
}

/// A TLS handshake failure (https URL to a plain-HTTP wiremock) must
/// render the `--insecure` hint.
#[tokio::test]
async fn tls_error_includes_insecure_hint() {
    use wiremock::MockServer;

    let mock = MockServer::start().await;
    // wiremock listens on plain HTTP. Connecting with https:// makes
    // reqwest/rustls fail the handshake.
    let plain_uri = mock.uri();
    let https_uri = plain_uri.replacen("http://", "https://", 1);

    let output = nifictl()
        .args(["--url", &https_uri, "--token", "dummy", "status"])
        .output()
        .expect("failed to run nifictl");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("hint: pass --insecure for dev environments only"),
        "stderr should include the --insecure hint: {stderr}"
    );
}
