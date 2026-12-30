//! Turns flags, environment variables and the active context into a client.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use nifi_rust_client::{NifiClient, NifiClientBuilder, NifiError};

use crate::config::{AuthConfig, Context};
use crate::error::CliError;
use crate::porcelain::token_cache;

// ---------------------------------------------------------------------------
// Auth resolution
// ---------------------------------------------------------------------------

/// Credentials given on the command line or in the environment.
#[derive(Default)]
pub struct Credentials {
    pub username: Option<String>,
    pub password: Option<String>,
    pub token: Option<String>,
}

/// Where the password for a login comes from.
///
/// The lookup happens only when a login is really needed, so a cached token
/// keeps working when the password is not available.
#[derive(PartialEq)]
pub enum PasswordSource {
    Value(String),
    /// The environment variable named by a context's `password_env`.
    ContextEnv {
        var: String,
        context: String,
    },
    /// Ask on the terminal.
    Prompt,
}

impl Credentials {
    /// Drop the environment credentials that `context` makes unnecessary.
    ///
    /// For a context named with `--context`. The variables may belong to another
    /// server, so they only fill in a password that the context does not have.
    pub fn yield_to(self, context: &Context) -> Self {
        let needs_password = matches!(
            context.auth,
            AuthConfig::Password {
                password: None,
                password_env: None,
                ..
            }
        );
        Self {
            username: None,
            password: self.password.filter(|_| needs_password),
            token: None,
        }
    }
}

impl PasswordSource {
    fn obtain(&self, username: &str, url: &str) -> Result<String, CliError> {
        match self {
            Self::Value(password) => Ok(password.clone()),
            Self::ContextEnv { var, context } => read_context_env(var, "password_env", context),
            Self::Prompt => crate::prompt::prompt_password(username, url),
        }
    }
}

impl fmt::Debug for PasswordSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(_) => f.write_str("Value(<redacted>)"),
            Self::ContextEnv { var, .. } => write!(f, "ContextEnv({var})"),
            Self::Prompt => f.write_str("Prompt"),
        }
    }
}

/// The authentication method to use.
#[derive(PartialEq)]
pub enum ResolvedAuth {
    Password {
        username: String,
        password: PasswordSource,
    },
    Token(String),
    Mtls {
        identity_path: String,
    },
}

impl fmt::Debug for ResolvedAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { username, password } => f
                .debug_struct("Password")
                .field("username", username)
                .field("password", password)
                .finish(),
            Self::Token(_) => f.write_str("Token(<redacted>)"),
            Self::Mtls { identity_path } => f
                .debug_struct("Mtls")
                .field("identity_path", identity_path)
                .finish(),
        }
    }
}

/// Pick the authentication method. Flags beat environment variables, which
/// beat the active context. Within one source a token beats a password.
///
/// A password without a username uses the username of a password context.
///
/// Credentials stored in the context are only used if `url` is its server.
fn resolve_auth(
    url: &str,
    flags: Credentials,
    env: Credentials,
    context: Option<&Context>,
) -> Result<ResolvedAuth, CliError> {
    if let Some(token) = flags.token {
        return Ok(ResolvedAuth::Token(token));
    }

    let context_username = match context.map(|c| &c.auth) {
        Some(AuthConfig::Password { username, .. }) => Some(username.clone()),
        _ => None,
    };
    let password_from_flags = flags.username.is_some()
        || (flags.password.is_some() && (env.username.is_some() || context_username.is_some()));

    if !password_from_flags && let Some(token) = env.token {
        return Ok(ResolvedAuth::Token(token));
    }

    let password = flags.password.or(env.password);
    if let Some(username) = flags.username.or(env.username) {
        return Ok(ResolvedAuth::Password {
            username,
            password: password.map_or(PasswordSource::Prompt, PasswordSource::Value),
        });
    }
    if let (Some(username), Some(password)) = (context_username, password) {
        return Ok(ResolvedAuth::Password {
            username,
            password: PasswordSource::Value(password),
        });
    }

    let context = context.ok_or_else(|| {
        CliError::User(
            "no authentication provided; set NIFI_TOKEN, or NIFI_USERNAME and NIFI_PASSWORD, \
             or configure a context with auth"
                .to_string(),
        )
    })?;
    let auth = resolve_auth_from_context(context);
    // The user types the answer to a prompt for the server that it names.
    let asks = matches!(
        auth,
        Ok(ResolvedAuth::Password {
            password: PasswordSource::Prompt,
            ..
        })
    );
    if !asks && !context.is_for(url) {
        return Err(CliError::User(format!(
            "the credentials of context '{}' are for {} and are not sent to {url}; use a context \
             for that server, or set NIFI_USERNAME and NIFI_PASSWORD, or NIFI_TOKEN",
            context.name, context.url
        )));
    }
    auth
}

/// Read the authentication method from a context.
fn resolve_auth_from_context(ctx: &Context) -> Result<ResolvedAuth, CliError> {
    match &ctx.auth {
        AuthConfig::Password {
            username,
            password,
            password_env,
        } => Ok(ResolvedAuth::Password {
            username: username.clone(),
            password: match (password, password_env) {
                (Some(password), _) => PasswordSource::Value(password.clone()),
                (None, Some(var)) => PasswordSource::ContextEnv {
                    var: var.clone(),
                    context: ctx.name.clone(),
                },
                (None, None) => PasswordSource::Prompt,
            },
        }),
        AuthConfig::Token { token, token_env } => match (token, token_env) {
            (Some(token), _) => Ok(ResolvedAuth::Token(token.clone())),
            (None, Some(var)) => {
                read_context_env(var, "token_env", &ctx.name).map(ResolvedAuth::Token)
            }
            (None, None) => Err(CliError::User(format!(
                "context '{}' has token auth but neither 'token' nor 'token_env' is set",
                ctx.name
            ))),
        },
        AuthConfig::Mtls {
            client_identity_path,
        } => Ok(ResolvedAuth::Mtls {
            identity_path: client_identity_path.clone(),
        }),
    }
}

/// Read an environment variable that a context setting points at.
fn read_context_env(var: &str, setting: &str, context: &str) -> Result<String, CliError> {
    std::env::var(var).map_err(|_| {
        CliError::User(format!(
            "env var '{var}' ({setting} for context '{context}') is not set"
        ))
    })
}

// ---------------------------------------------------------------------------
// Connection parameters
// ---------------------------------------------------------------------------

/// The server to talk to. This is all a `--dry-run` needs.
#[derive(Debug, Clone)]
pub struct Target {
    pub url: String,
    pub insecure: bool,
}

impl Target {
    /// Flags beat the context. `--insecure` can only switch checks off.
    ///
    /// The context's `insecure` applies only to the context's own server, so that
    /// `--url` cannot reach another one without certificate checks.
    pub fn resolve(
        url: Option<String>,
        insecure: bool,
        context: Option<&Context>,
    ) -> Result<Self, CliError> {
        let context_insecure =
            context.is_some_and(|c| c.insecure && url.as_ref().is_none_or(|url| c.is_for(url)));
        let url = url
            .or_else(|| context.map(|c| c.url.clone()))
            .ok_or_else(|| {
                CliError::User(
                    "no NiFi URL provided; use --url or set a context in the config file"
                        .to_string(),
                )
            })?;
        if has_user_info(&url) {
            return Err(CliError::User(
                "the NiFi URL must not contain a username or password; \
                 use NIFI_USERNAME and NIFI_PASSWORD or a context"
                    .to_string(),
            ));
        }
        Ok(Self {
            url,
            insecure: insecure || context_insecure,
        })
    }

    fn builder(&self) -> Result<NifiClientBuilder, CliError> {
        Ok(NifiClientBuilder::new(&self.url)?
            .connect_timeout(Duration::from_secs(30))
            .danger_accept_invalid_certs(self.insecure))
    }

    /// A client for `--dry-run`. Handlers never send anything with it.
    pub fn offline_client(&self) -> Result<NifiClient, CliError> {
        Ok(self.builder()?.build()?)
    }
}

/// `true` for URLs such as `https://user:password@nifi:8443`.
pub(crate) fn has_user_info(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or(rest);
    authority.contains('@')
}

/// Everything needed to connect and authenticate.
#[derive(Debug)]
pub struct ResolvedParams {
    pub target: Target,
    pub auth: ResolvedAuth,
    pub ca_cert_path: Option<String>,
    pub proxied_entities_chain: Option<String>,
}

impl ResolvedParams {
    /// Merge flags, environment and context. See [`resolve_auth`] for the
    /// order in which credentials are considered.
    pub fn resolve(
        target: Target,
        flags: Credentials,
        env: Credentials,
        context: Option<&Context>,
    ) -> Result<Self, CliError> {
        if context.is_some_and(|c| c.version_strategy.is_some()) {
            eprintln!(
                "warning: version_strategy has no effect any more and can be deleted \
                 from the config file"
            );
        }
        let chain = context
            .filter(|c| c.is_for(&target.url))
            .and_then(|c| c.proxied_entities_chain.clone());
        Ok(Self {
            auth: resolve_auth(&target.url, flags, env, context)?,
            target,
            ca_cert_path: context.and_then(|c| c.ca_cert_path.clone()),
            proxied_entities_chain: chain,
        })
    }

    /// Build a client with all TLS and proxy settings but no session yet.
    fn unauthenticated_client(&self) -> Result<NifiClient, CliError> {
        let mut builder = self.target.builder()?;
        if let Some(path) = &self.ca_cert_path {
            builder = builder.add_root_certificate(&read_pem("ca_cert_path", path)?);
        }
        if let Some(chain) = &self.proxied_entities_chain {
            builder = builder.proxied_entities_chain(chain.clone())?;
        }
        if let ResolvedAuth::Mtls { identity_path } = &self.auth {
            builder =
                builder.client_identity_pem(&read_pem("client_identity_path", identity_path)?)?;
        }
        Ok(builder.build()?)
    }

    /// Connect and authenticate without looking at the token cache.
    ///
    /// Only a password causes a request. The server sees a token or certificate
    /// with the first command.
    pub async fn connect(&self) -> Result<NifiClient, CliError> {
        let client = self.unauthenticated_client()?;
        match &self.auth {
            ResolvedAuth::Password { username, password } => {
                let password = password.obtain(username, &self.target.url)?;
                client.login(username, &password).await?;
            }
            ResolvedAuth::Token(token) => client.set_token(token.clone()).await,
            // The certificate is part of the client.
            ResolvedAuth::Mtls { .. } => {}
        }
        Ok(client)
    }

    /// Like [`Self::connect`], but reuse the token in `cache_file` if it was
    /// issued for the same server and user and has not expired.
    ///
    /// If the server rejects the cached token, log in again. The rejection
    /// is reported when no password is available for that.
    pub async fn connect_with_cache(&self, cache_file: &Path) -> Result<NifiClient, CliError> {
        let ResolvedAuth::Password { username, password } = &self.auth else {
            return self.connect().await;
        };
        let Some(token) = token_cache::read(cache_file, &self.target.url, username) else {
            return self.connect().await;
        };

        let client = self.unauthenticated_client()?;
        client.set_token(token).await;
        match client.server_version().await {
            // Not every user may read the version, and it may be unreadable, but the
            // token was accepted.
            Ok(_) | Err(NifiError::Forbidden { .. } | NifiError::InvalidServerVersion { .. }) => {
                Ok(client)
            }
            Err(rejected @ NifiError::Unauthorized { .. }) => {
                let Ok(password) = password.obtain(username, &self.target.url) else {
                    return Err(rejected.into());
                };
                tracing::info!("cached token was rejected, logging in again");
                client.login(username, &password).await?;
                Ok(client)
            }
            Err(e) => Err(e.into()),
        }
    }
}

impl ResolvedParams {
    /// Ask the server to revoke the cached token. `false` if there is no
    /// usable token for this server and user.
    pub async fn revoke_cached_token(&self, cache_file: &Path) -> Result<bool, CliError> {
        const TIMEOUT: Duration = Duration::from_secs(10);

        let ResolvedAuth::Password { username, .. } = &self.auth else {
            return Ok(false);
        };
        let Some(token) = token_cache::read(cache_file, &self.target.url, username) else {
            return Ok(false);
        };
        let client = self.unauthenticated_client()?;
        client.set_token(token).await;
        match tokio::time::timeout(TIMEOUT, client.logout()).await {
            Ok(Ok(())) => Ok(true),
            // The server does not accept the token any more.
            Ok(Err(NifiError::Unauthorized { .. })) => Ok(true),
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(CliError::User("the server did not answer".to_string())),
        }
    }
}

/// Read a certificate file. The error names the config setting and the path.
fn read_pem(setting: &str, path: &str) -> Result<Vec<u8>, CliError> {
    std::fs::read(path).map_err(|e| {
        CliError::Io(std::io::Error::new(
            e.kind(),
            format!("cannot read {setting} '{path}': {e}"),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTX_URL: &str = "https://from-ctx.example";

    fn creds(username: &str, password: &str, token: &str) -> Credentials {
        let opt = |s: &str| (!s.is_empty()).then(|| s.to_string());
        Credentials {
            username: opt(username),
            password: opt(password),
            token: opt(token),
        }
    }

    fn context(auth: AuthConfig) -> Context {
        Context {
            name: "test".into(),
            url: CTX_URL.into(),
            insecure: true,
            auth,
            ca_cert_path: None,
            proxied_entities_chain: None,
            version_strategy: None,
        }
    }

    fn password_context() -> Context {
        context(AuthConfig::Password {
            username: "ctx-user".into(),
            password: None,
            password_env: Some("CTX_PW".into()),
        })
    }

    fn password(username: &str, value: &str) -> ResolvedAuth {
        ResolvedAuth::Password {
            username: username.into(),
            password: PasswordSource::Value(value.into()),
        }
    }

    #[test]
    fn urls_with_credentials_are_refused() {
        for url in [
            "https://u:p@nifi",
            "https://u@nifi:8443/x",
            "http://u:p@nifi?q",
        ] {
            let error = Target::resolve(Some(url.into()), false, None).unwrap_err();
            assert!(!error.to_string().contains("u:p"), "{error}");
        }
        assert!(!has_user_info("https://nifi:8443/a@b?c@d"));
    }

    #[test]
    fn auth_precedence() {
        let none = || creds("", "", "");
        let ctx = password_context();
        let cases = [
            // A token flag beats everything.
            (
                creds("u", "p", "flag"),
                creds("", "", "env"),
                ResolvedAuth::Token("flag".into()),
            ),
            // Any flag beats every environment variable.
            (
                creds("u", "p", ""),
                creds("e", "ep", "env"),
                password("u", "p"),
            ),
            (
                creds("", "p", ""),
                creds("e", "ep", "env"),
                password("e", "p"),
            ),
            (
                creds("", "p", ""),
                creds("", "", "env"),
                password("ctx-user", "p"),
            ),
            (
                creds("u", "", ""),
                creds("", "ep", "env"),
                password("u", "ep"),
            ),
            // The environment beats the context.
            (
                none(),
                creds("e", "ep", "env"),
                ResolvedAuth::Token("env".into()),
            ),
            (none(), creds("e", "ep", ""), password("e", "ep")),
            (none(), creds("", "ep", ""), password("ctx-user", "ep")),
            // The context's password is looked up later.
            (
                none(),
                none(),
                ResolvedAuth::Password {
                    username: "ctx-user".into(),
                    password: PasswordSource::ContextEnv {
                        var: "CTX_PW".into(),
                        context: "test".into(),
                    },
                },
            ),
        ];
        for (i, (flags, env, expected)) in cases.into_iter().enumerate() {
            assert_eq!(
                resolve_auth(CTX_URL, flags, env, Some(&ctx)).unwrap(),
                expected,
                "case {i}"
            );
        }
    }

    #[test]
    fn a_named_context_beats_the_environment() {
        let auth = |flags, ctx: &Context| {
            let env = creds("e", "ep", "env").yield_to(ctx);
            resolve_auth(CTX_URL, flags, env, Some(ctx)).unwrap()
        };
        let none = || creds("", "", "");
        let ctx = password_context();
        assert_eq!(auth(none(), &ctx), resolve_auth_from_context(&ctx).unwrap());
        // Flags still win.
        assert_eq!(auth(creds("", "p", ""), &ctx), password("ctx-user", "p"));

        let without_source = context(AuthConfig::Password {
            username: "ctx-user".into(),
            password: None,
            password_env: None,
        });
        assert_eq!(auth(none(), &without_source), password("ctx-user", "ep"));

        let mtls = context(AuthConfig::Mtls {
            client_identity_path: "id.pem".into(),
        });
        assert!(matches!(auth(none(), &mtls), ResolvedAuth::Mtls { .. }));
    }

    #[test]
    fn password_without_any_username_does_not_replace_other_auth() {
        let ctx = context(AuthConfig::Mtls {
            client_identity_path: "id.pem".into(),
        });
        let auth =
            resolve_auth(CTX_URL, creds("", "p", ""), creds("", "", ""), Some(&ctx)).unwrap();
        assert!(matches!(auth, ResolvedAuth::Mtls { .. }));
        assert!(resolve_auth(CTX_URL, creds("", "p", ""), creds("", "", ""), None).is_err());
    }

    #[test]
    fn debug_output_hides_secrets() {
        let auths = [
            password("admin", "hunter2"),
            ResolvedAuth::Token("hunter2".into()),
        ];
        for auth in auths {
            let text = format!("{auth:?}");
            assert!(!text.contains("hunter2"), "{text}");
        }
    }

    #[test]
    fn target_prefers_the_flag_and_falls_back_to_the_context() {
        let ctx = password_context();
        let target = Target::resolve(Some("https://flag".into()), false, Some(&ctx)).unwrap();
        assert_eq!(target.url, "https://flag");
        let target = Target::resolve(None, false, Some(&ctx)).unwrap();
        assert_eq!(target.url, "https://from-ctx.example");
        assert!(target.insecure);
        assert!(Target::resolve(None, false, None).is_err());
        assert!(target.insecure);
        let insecure = |url: &str| {
            Target::resolve(Some(url.into()), false, Some(&ctx))
                .unwrap()
                .insecure
        };
        assert!(insecure("https://from-ctx.example/"));
        assert!(!insecure("https://prod.example"));
    }
}
