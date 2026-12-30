//! `nifictl login` and `nifictl logout`.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::client_factory::{ResolvedAuth, ResolvedParams};
use crate::error::CliError;
use crate::jwt;
use crate::porcelain::token_cache;

/// Warn if a new token expires sooner than this. NiFi limits tokens to 12
/// hours, so the threshold has to stay well below that.
const EXPIRY_WARNING_THRESHOLD: Duration = Duration::from_secs(3600);

/// The warning for a token that expires soon. `None` if it lasts long enough
/// or its expiry cannot be read.
fn expiry_warning_for(token: &str, now: SystemTime) -> Option<String> {
    let remaining = jwt::expiry_remaining(token, now)?;
    (remaining < EXPIRY_WARNING_THRESHOLD)
        .then(|| format!("warning: token expires in {}m", remaining.as_secs() / 60))
}

/// Authenticate and cache the token in `cache_file`.
///
/// Only password auth has something to cache. For token and mTLS auth this
/// checks that the server accepts the credentials.
pub async fn login(params: &ResolvedParams, cache_file: &Path) -> Result<(), CliError> {
    let client = params.connect().await?;
    let url = &params.target.url;
    match &params.auth {
        ResolvedAuth::Password { username, .. } => {
            if let Some(token) = client.token().await {
                token_cache::write(cache_file, url, username, &token)?;
                eprintln!("Logged in to {url} (token cached)");
                if let Some(warning) = expiry_warning_for(&token, SystemTime::now()) {
                    eprintln!("{warning}");
                }
            }
        }
        auth => {
            client.server_version().await?;
            eprintln!("{}", nothing_cached_message(auth, url));
        }
    }
    // Not every user may read the version. That does not make the login fail.
    if let Ok(version) = client.server_version().await {
        eprintln!("NiFi version: {version}");
    }
    Ok(())
}

fn nothing_cached_message(auth: &ResolvedAuth, url: &str) -> String {
    let credential = match auth {
        ResolvedAuth::Mtls { .. } => "client certificate",
        ResolvedAuth::Token(_) | ResolvedAuth::Password { .. } => "token",
    };
    format!(
        "{url} accepts the configured {credential}. It is sent with every command, \
         so nothing was cached."
    )
}

/// Revoke the cached token of a context on the server and delete it.
///
/// `params` is `None` if the server is not known. The file is deleted even if
/// the token cannot be revoked.
pub async fn logout(context_name: &str, params: Option<&ResolvedParams>) -> Result<(), CliError> {
    let cache_file = token_cache::cache_path(context_name)?;
    let revoked = match params {
        Some(params) => params.revoke_cached_token(&cache_file).await,
        None => Ok(false),
    };
    if let Err(e) = &revoked {
        let e = e.to_string();
        eprintln!(
            "warning: the server did not revoke the token, so it stays valid until it expires: {}",
            crate::output::printable(&e)
        );
    }
    if token_cache::remove(&cache_file)? {
        let what = if matches!(revoked, Ok(true)) {
            "revoked and deleted"
        } else {
            "deleted"
        };
        eprintln!("Logged out (token {what} for context '{context_name}')");
    } else {
        eprintln!("No cached token for context '{context_name}'");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::jwt_expiring_at;
    use std::time::UNIX_EPOCH;

    #[test]
    fn warns_only_below_one_hour() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let warning =
            |seconds: i64| expiry_warning_for(&jwt_expiring_at(1_700_000_000 + seconds), now);
        assert_eq!(
            warning(17 * 60).as_deref(),
            Some("warning: token expires in 17m")
        );
        assert_eq!(warning(3600), None);
        assert_eq!(warning(12 * 3600), None);
        assert_eq!(expiry_warning_for("garbage", now), None);
    }

    #[test]
    fn message_names_the_credential() {
        let mtls = ResolvedAuth::Mtls {
            identity_path: "id.pem".into(),
        };
        let message = nothing_cached_message(&mtls, "https://nifi");
        assert!(message.contains("client certificate"), "{message}");
        assert!(message.contains("nothing was cached"), "{message}");
    }
}
