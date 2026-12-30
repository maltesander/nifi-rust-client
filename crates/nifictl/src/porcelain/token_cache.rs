//! The token cache written by `nifictl login`.
//!
//! `~/.nifictl/tokens/<context>` holds a token together with the server and
//! user it was issued for. It is reused only for that exact pair, so a token
//! never reaches another server and never acts for another user.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::error::CliError;
use crate::jwt;

/// Tokens that expire within this window count as expired, so that a token
/// does not run out while a request is in flight.
const FRESHNESS_SKEW: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize)]
struct Entry {
    url: String,
    username: String,
    token: String,
}

/// `https://nifi/` and `https://nifi` are the same server.
fn normalize_url(url: &str) -> &str {
    url.trim_end_matches('/')
}

/// The cache file for a context.
///
/// The name must have passed [`crate::dispatch::validate_context_name`],
/// because it becomes part of the path.
pub(crate) fn cache_path(context_name: &str) -> Result<PathBuf, CliError> {
    debug_assert!(
        crate::dispatch::validate_context_name(context_name).is_ok(),
        "cache_path called with unvalidated context name: {context_name:?}"
    );
    let dir = crate::config::nifictl_dir().ok_or_else(|| {
        CliError::User("cannot find your home directory for the token cache; set HOME".to_string())
    })?;
    Ok(dir.join("tokens").join(context_name))
}

/// Return the cached token if it was issued to `username` by the server at
/// `url` and is still valid for a while. Anything else is a cache miss,
/// including files written by versions that stored only the token.
pub(crate) fn read(path: &Path, url: &str, username: &str) -> Option<String> {
    let entry: Entry = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let matches = entry.url == normalize_url(url) && entry.username == username;
    (matches && is_token_fresh(&entry.token, SystemTime::now())).then_some(entry.token)
}

/// Write the cache file. On Unix only the owner can read it, from the moment
/// it is created.
///
/// The token goes into a new file that then replaces `path`, so a symlink or a
/// readable file that is already there is never written to.
pub(crate) fn write(path: &Path, url: &str, username: &str, token: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        let mut dir = std::fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Not fatal: the file itself is private as well.
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }

    let entry = Entry {
        url: normalize_url(url).to_string(),
        username: username.to_string(),
        token: token.to_string(),
    };
    let content = serde_json::to_string(&entry)?;

    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    // Left over from a crashed process that had the same id.
    let _ = std::fs::remove_file(&temp);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = options
        .open(&temp)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Delete the cache file. Returns `false` if there was none.
pub(crate) fn remove(path: &Path) -> io::Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!("cannot delete cached token {}: {e}", path.display()),
        )),
    }
}

/// `true` if the token's `exp` claim is more than [`FRESHNESS_SKEW`] away.
/// Tokens without a readable `exp` are never fresh.
fn is_token_fresh(token: &str, now: SystemTime) -> bool {
    jwt::expiry_remaining(token, now).is_some_and(|remaining| remaining > FRESHNESS_SKEW)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::jwt_expiring_at;
    use std::time::UNIX_EPOCH;

    const URL: &str = "https://nifi:8443";

    fn fresh_token() -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        jwt_expiring_at(now.as_secs() as i64 + 3600)
    }

    #[test]
    fn read_requires_the_same_url_and_user() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokens/ctx");
        let token = fresh_token();
        write(&path, "https://nifi:8443/", "admin", &token).unwrap();

        assert_eq!(read(&path, URL, "admin"), Some(token.clone()));
        assert_eq!(read(&path, "https://nifi:8443/", "admin"), Some(token));
        assert_eq!(read(&path, "https://other:8443", "admin"), None);
        assert_eq!(read(&path, "http://nifi:8443", "admin"), None);
        assert_eq!(read(&path, URL, "bob"), None);
        assert_eq!(read(&path, URL, "Admin"), None);
    }

    #[test]
    fn missing_raw_and_expired_entries_are_misses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ctx");
        assert_eq!(read(&path, URL, "admin"), None);
        std::fs::write(&path, fresh_token()).unwrap();
        assert_eq!(read(&path, URL, "admin"), None);
        write(&path, URL, "admin", &jwt_expiring_at(1)).unwrap();
        assert_eq!(read(&path, URL, "admin"), None);
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private_even_if_it_existed_before() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ctx");

        write(&path, URL, "admin", "a-long-first-token").unwrap();
        assert_eq!(mode(&path), 0o600);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write(&path, URL, "admin", "t").unwrap();
        assert_eq!(mode(&path), 0o600);
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.ends_with("\"token\":\"t\"}"), "{content}");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_replaced_and_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, "untouched").unwrap();
        let path = dir.path().join("ctx");
        std::os::unix::fs::symlink(&victim, &path).unwrap();

        write(&path, URL, "admin", "t").unwrap();

        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");
        assert!(!path.symlink_metadata().unwrap().is_symlink());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn remove_reports_whether_a_file_existed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ctx");
        assert!(!remove(&path).unwrap());
        std::fs::write(&path, "x").unwrap();
        assert!(remove(&path).unwrap());
        assert!(!path.exists());
    }

    #[test]
    fn freshness_needs_more_than_the_skew() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let token = |offset: i64| jwt_expiring_at(1_700_000_000 + offset);
        assert!(is_token_fresh(&token(3600), now));
        assert!(!is_token_fresh(&token(30), now));
        assert!(!is_token_fresh(&token(-60), now));
        assert!(!is_token_fresh("garbage", now));
    }
}
