use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

// ---------------------------------------------------------------------------
// Structs
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct Config {
    pub current_context: Option<String>,
    #[serde(default)]
    pub contexts: Vec<Context>,
}

#[derive(Debug, Deserialize)]
pub struct Context {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub insecure: bool,
    pub ca_cert_path: Option<String>,
    pub proxied_entities_chain: Option<String>,
    /// Has no effect. Accepted so that existing files stay valid.
    pub version_strategy: Option<String>,
    pub auth: AuthConfig,
}

impl Context {
    /// Whether `url` is the server of this context.
    pub fn is_for(&self, url: &str) -> bool {
        url.trim_end_matches('/') == self.url.trim_end_matches('/')
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AuthConfig {
    Password {
        username: String,
        password_env: Option<String>,
        password: Option<String>,
    },
    Token {
        token_env: Option<String>,
        token: Option<String>,
    },
    Mtls {
        client_identity_path: String,
    },
}

/// Secrets are shown as `<redacted>`.
impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redact = |secret: &Option<String>| secret.as_ref().map(|_| "<redacted>");
        match self {
            Self::Password {
                username,
                password_env,
                password,
            } => f
                .debug_struct("Password")
                .field("username", username)
                .field("password_env", password_env)
                .field("password", &redact(password))
                .finish(),
            Self::Token { token_env, token } => f
                .debug_struct("Token")
                .field("token_env", token_env)
                .field("token", &redact(token))
                .finish(),
            Self::Mtls {
                client_identity_path,
            } => f
                .debug_struct("Mtls")
                .field("client_identity_path", client_identity_path)
                .finish(),
        }
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum ConfigError {
    Io(std::io::Error),
    /// What is wrong, without the offending line. It may hold a secret.
    Parse(String),
    UnknownContext(String),
    PlaintextSecret {
        name: String,
        kind: &'static str,
        env_alternative: &'static str,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io(e) => write!(f, "failed to read config file: {e}"),
            ConfigError::Parse(e) => write!(f, "failed to parse config file: {e}"),
            ConfigError::UnknownContext(name) => {
                write!(f, "current_context '{name}' not found in contexts")
            }
            ConfigError::PlaintextSecret {
                name,
                kind,
                env_alternative,
            } => write!(
                f,
                "context '{name}' has a plaintext {kind} in config; \
                 set NIFICTL_ALLOW_PLAINTEXT_SECRETS=1 or move it to {env_alternative}"
            ),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io(e) => Some(e),
            ConfigError::Parse(_) | ConfigError::UnknownContext(_) => None,
            ConfigError::PlaintextSecret { .. } => None,
        }
    }
}

impl From<std::io::Error> for ConfigError {
    fn from(e: std::io::Error) -> Self {
        ConfigError::Io(e)
    }
}

// ---------------------------------------------------------------------------
// Config methods
// ---------------------------------------------------------------------------

impl Config {
    /// Load and validate a config from the given path.
    ///
    /// On Unix, also warn about secrets that other local users can read.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let raw = std::fs::read_to_string(path)?;
        let config: Config = parse_toml(&raw)?;
        config.validate()?;
        #[cfg(unix)]
        for warning in permission_warnings(path, &config) {
            eprintln!("warning: {warning}");
        }
        Ok(config)
    }

    /// Look up a context by name.
    pub fn find_context(&self, name: &str) -> Option<&Context> {
        self.contexts.iter().find(|c| c.name == name)
    }

    /// Validate the config.
    ///
    /// - Refuses plaintext `password` or `token` fields by default, returning
    ///   `ConfigError::PlaintextSecret`. Set the environment variable
    ///   `NIFICTL_ALLOW_PLAINTEXT_SECRETS=1` (or `true` / `TRUE`) to
    ///   downgrade the refusal to a stderr warning.
    /// - Returns `ConfigError::UnknownContext` when `current_context` names a
    ///   context that doesn't exist in `contexts`.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let allow_plaintext = matches!(
            std::env::var("NIFICTL_ALLOW_PLAINTEXT_SECRETS").as_deref(),
            Ok("1") | Ok("true") | Ok("TRUE")
        );

        for ctx in &self.contexts {
            match &ctx.auth {
                AuthConfig::Password {
                    password: Some(_), ..
                } => {
                    if allow_plaintext {
                        eprintln!(
                            "warning: context '{}' has a plaintext password in config; \
                             allowed via NIFICTL_ALLOW_PLAINTEXT_SECRETS, prefer password_env",
                            ctx.name
                        );
                    } else {
                        return Err(ConfigError::PlaintextSecret {
                            name: ctx.name.clone(),
                            kind: "password",
                            env_alternative: "password_env",
                        });
                    }
                }
                AuthConfig::Token { token: Some(_), .. } => {
                    if allow_plaintext {
                        eprintln!(
                            "warning: context '{}' has a plaintext token in config; \
                             allowed via NIFICTL_ALLOW_PLAINTEXT_SECRETS, prefer token_env",
                            ctx.name
                        );
                    } else {
                        return Err(ConfigError::PlaintextSecret {
                            name: ctx.name.clone(),
                            kind: "token",
                            env_alternative: "token_env",
                        });
                    }
                }
                _ => {}
            }
        }

        if let Some(current) = &self.current_context
            && self.find_context(current).is_none()
        {
            return Err(ConfigError::UnknownContext(current.clone()));
        }

        Ok(())
    }

    /// The default config file, `~/.nifictl/config.toml`. `None` without a
    /// home directory.
    pub fn default_path() -> Option<PathBuf> {
        Some(nifictl_dir()?.join("config.toml"))
    }
}

/// Parse TOML. The error names the line but does not quote it, because a config
/// line can hold a password.
pub(crate) fn parse_toml<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, ConfigError> {
    toml::from_str(raw).map_err(|e| {
        let line = e
            .span()
            .and_then(|span| raw.get(..span.start))
            .map(|before| format!("line {}: ", before.matches('\n').count() + 1))
            .unwrap_or_default();
        ConfigError::Parse(format!("{line}{}", e.message()))
    })
}

/// The directory for the config file and the token cache, `~/.nifictl`.
///
/// `None` without a home directory. There is no fallback to the current
/// directory, because a config planted there could send secrets to any server.
pub(crate) fn nifictl_dir() -> Option<PathBuf> {
    std::env::home_dir()
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".nifictl"))
}

/// `true` if the group or other users have any access to the file.
#[cfg(unix)]
fn is_open_to_others(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|md| md.permissions().mode() & 0o077 != 0)
}

/// One warning for each file with secrets that other local users can access:
/// the config itself if it holds a plaintext secret, and any mTLS identity
/// file it names.
#[cfg(unix)]
fn permission_warnings(path: &Path, config: &Config) -> Vec<String> {
    let has_plaintext_secret = config.contexts.iter().any(|ctx| {
        matches!(
            &ctx.auth,
            AuthConfig::Password {
                password: Some(_),
                ..
            } | AuthConfig::Token { token: Some(_), .. }
        )
    });
    let identities = config.contexts.iter().filter_map(|ctx| match &ctx.auth {
        AuthConfig::Mtls {
            client_identity_path,
        } => Some(Path::new(client_identity_path)),
        _ => None,
    });
    let mut files: Vec<&Path> = has_plaintext_secret
        .then_some(path)
        .into_iter()
        .chain(identities)
        .filter(|file| is_open_to_others(file))
        .collect();
    files.dedup();
    files
        .into_iter()
        .map(|file| {
            let file = file.display();
            format!(
                "{file} contains credentials and is open to other users; run 'chmod 600 {file}'"
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Serializes tests that mutate NIFICTL_ALLOW_PLAINTEXT_SECRETS so they
    // don't race each other under cargo's default parallel runner.
    // `std::env::set_var` is process-global; unrelated tests don't touch
    // this variable, so a local mutex is enough.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    const FULL_CONFIG: &str = r#"
current_context = "prod"

[[contexts]]
name = "prod"
url = "https://nifi-prod:8443"
insecure = false
ca_cert_path = "/etc/ssl/nifi-ca.pem"
proxied_entities_chain = "<CN=admin>"
version_strategy = "closest"

[contexts.auth]
type = "password"
username = "admin"
password_env = "NIFI_PASSWORD"

[[contexts]]
name = "staging"
url = "https://nifi-staging:8443"
insecure = true

[contexts.auth]
type = "token"
token_env = "NIFI_TOKEN"

[[contexts]]
name = "mtls"
url = "https://nifi-mtls:8443"

[contexts.auth]
type = "mtls"
client_identity_path = "/etc/ssl/client.pem"
"#;

    #[test]
    fn parse_full_config() {
        let config: Config = toml::from_str(FULL_CONFIG).expect("should parse");

        assert_eq!(config.current_context.as_deref(), Some("prod"));
        assert_eq!(config.contexts.len(), 3);

        // prod: password auth via env
        let prod = &config.contexts[0];
        assert_eq!(prod.name, "prod");
        assert_eq!(prod.url, "https://nifi-prod:8443");
        assert!(!prod.insecure);
        assert_eq!(prod.ca_cert_path.as_deref(), Some("/etc/ssl/nifi-ca.pem"));
        assert_eq!(prod.proxied_entities_chain.as_deref(), Some("<CN=admin>"));
        assert_eq!(prod.version_strategy.as_deref(), Some("closest"));
        match &prod.auth {
            AuthConfig::Password {
                username,
                password_env,
                password,
            } => {
                assert_eq!(username, "admin");
                assert_eq!(password_env.as_deref(), Some("NIFI_PASSWORD"));
                assert!(password.is_none());
            }
            other => panic!("expected Password auth, got {other:?}"),
        }

        // staging: token auth via env
        let staging = &config.contexts[1];
        assert_eq!(staging.name, "staging");
        assert!(staging.insecure);
        match &staging.auth {
            AuthConfig::Token { token_env, token } => {
                assert_eq!(token_env.as_deref(), Some("NIFI_TOKEN"));
                assert!(token.is_none());
            }
            other => panic!("expected Token auth, got {other:?}"),
        }

        // mtls
        let mtls = &config.contexts[2];
        assert_eq!(mtls.name, "mtls");
        match &mtls.auth {
            AuthConfig::Mtls {
                client_identity_path,
            } => {
                assert_eq!(client_identity_path, "/etc/ssl/client.pem");
            }
            other => panic!("expected Mtls auth, got {other:?}"),
        }
    }

    #[test]
    fn parse_password_plaintext_still_deserializes() {
        let toml_str = r#"
[[contexts]]
name = "dev"
url = "https://nifi-dev:8443"

[contexts.auth]
type = "password"
username = "admin"
password = "s3cr3t"
"#;
        // Parsing succeeds. validate() is what refuses the plaintext password.
        let config: Config = toml::from_str(toml_str).expect("should parse");
        match &config.contexts[0].auth {
            AuthConfig::Password { password, .. } => {
                assert_eq!(password.as_deref(), Some("s3cr3t"));
            }
            other => panic!("expected Password auth, got {other:?}"),
        }
    }

    #[test]
    fn plaintext_password_refused_by_default() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: ENV_LOCK serializes all tests in this module that touch
        // NIFICTL_ALLOW_PLAINTEXT_SECRETS, and the config tests use no
        // threads internally.
        unsafe {
            std::env::remove_var("NIFICTL_ALLOW_PLAINTEXT_SECRETS");
        }
        let raw = r#"
current_context = "prod"
[[contexts]]
name = "prod"
url = "https://nifi:8443"
[contexts.auth]
type = "password"
username = "admin"
password = "hunter2"
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        let err = cfg.validate().unwrap_err();
        assert!(matches!(err, ConfigError::PlaintextSecret { .. }));
    }

    #[test]
    fn plaintext_token_refused_by_default() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            std::env::remove_var("NIFICTL_ALLOW_PLAINTEXT_SECRETS");
        }
        let raw = r#"
current_context = "prod"
[[contexts]]
name = "prod"
url = "https://nifi:8443"
[contexts.auth]
type = "token"
token = "abc.def.ghi"
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        let err = cfg.validate().unwrap_err();
        assert!(matches!(err, ConfigError::PlaintextSecret { .. }));
    }

    #[test]
    fn plaintext_allowed_with_env_escape_hatch() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            std::env::set_var("NIFICTL_ALLOW_PLAINTEXT_SECRETS", "1");
        }
        let raw = r#"
current_context = "prod"
[[contexts]]
name = "prod"
url = "https://nifi:8443"
[contexts.auth]
type = "password"
username = "admin"
password = "hunter2"
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        let result = cfg.validate();
        unsafe {
            std::env::remove_var("NIFICTL_ALLOW_PLAINTEXT_SECRETS");
        }
        assert!(
            result.is_ok(),
            "validate should succeed when env allows: {result:?}"
        );
    }

    #[test]
    fn unknown_current_context_is_error() {
        let toml_str = r#"
current_context = "nonexistent"

[[contexts]]
name = "dev"
url = "https://nifi-dev:8443"

[contexts.auth]
type = "token"
token_env = "NIFI_TOKEN"
"#;
        let config: Config = toml::from_str(toml_str).expect("should parse");
        let result = config.validate();
        assert!(
            matches!(result, Err(ConfigError::UnknownContext(ref name)) if name == "nonexistent"),
            "expected UnknownContext error, got {result:?}"
        );
    }

    #[test]
    fn debug_output_hides_secrets() {
        let toml_str = r#"
[[contexts]]
name = "a"
url = "https://nifi"
auth = { type = "password", username = "admin", password = "hunter2" }
[[contexts]]
name = "b"
url = "https://nifi"
auth = { type = "token", token = "hunter2" }
"#;
        let config: Config = toml::from_str(toml_str).unwrap();
        let text = format!("{config:?}");
        assert!(text.contains("admin"), "{text}");
        assert!(!text.contains("hunter2"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn permission_warnings_name_each_exposed_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        let key_path = dir.path().join("identity.pem");
        let raw = format!(
            r#"
[[contexts]]
name = "a"
url = "https://nifi"
auth = {{ type = "password", username = "admin", password = "hunter2" }}
[[contexts]]
name = "b"
url = "https://nifi"
auth = {{ type = "mtls", client_identity_path = "{}" }}
"#,
            key_path.display()
        );
        std::fs::write(&config_path, &raw).unwrap();
        std::fs::write(&key_path, "x").unwrap();
        let config: Config = toml::from_str(&raw).unwrap();
        let warnings = |config_mode, key_mode| {
            for (file, mode) in [(&config_path, config_mode), (&key_path, key_mode)] {
                std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode)).unwrap();
            }
            permission_warnings(&config_path, &config)
        };

        assert!(warnings(0o600, 0o600).is_empty());
        let both = warnings(0o644, 0o640);
        assert_eq!(both.len(), 2);
        assert!(both[0].starts_with(&config_path.display().to_string()));
        assert!(both[1].starts_with(&key_path.display().to_string()));
        assert_eq!(warnings(0o644, 0o600).len(), 1);
        assert_eq!(warnings(0o600, 0o644).len(), 1);
    }
}
