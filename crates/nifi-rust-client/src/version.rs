//! The version of the server and the checks for API that not every version has.

use std::sync::OnceLock;

use semver::Version;
use serde::Deserialize;
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::client::truncate_for_log;
use crate::error::{
    AuthSnafu, InvalidServerVersionSnafu, UnsupportedEndpointSnafu, UnsupportedQueryParamSnafu,
};
use crate::{NifiClient, NifiError};

// `NEWEST_KNOWN`: the newest NiFi version, as major and minor, that the generated
// code covers.
include!(concat!(env!("OUT_DIR"), "/newest.rs"));

/// A run of NiFi versions, as major and minor. A patch release does not change
/// the API.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VersionRange {
    /// First version that has the item.
    pub since: (u64, u64),
    /// First version that no longer has it.
    pub removed_in: Option<(u64, u64)>,
}

impl VersionRange {
    fn contains(&self, version: &Version) -> bool {
        let version = (version.major, version.minor);
        version >= self.since && self.removed_in.is_none_or(|removed| version < removed)
    }
}

impl std::fmt::Display for VersionRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (major, minor) = self.since;
        write!(f, "{major}.{minor}")?;
        match self.removed_in {
            None => f.write_str(" or newer"),
            Some((major, 0)) => write!(f, " to before {major}.0"),
            Some((major, minor)) if (major, minor - 1) == self.since => Ok(()),
            Some((major, minor)) => write!(f, " to {major}.{}", minor - 1),
        }
    }
}

fn describe(ranges: &[VersionRange]) -> String {
    let ranges: Vec<String> = ranges.iter().map(VersionRange::to_string).collect();
    ranges.join(", ")
}

/// Parse the version NiFi reports. Vendor builds do not always use three numbers,
/// for example `2.3.0.4.10.0.0-147`, so the first two are enough.
fn parse_version(text: &str) -> Option<Version> {
    if let Ok(version) = Version::parse(text) {
        return Some(version);
    }
    let mut parts = text.split(['.', '-']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some(Version::new(major, minor, patch))
}

/// The version of the server, once it is known.
#[derive(Default)]
pub(crate) struct ServerVersion {
    version: OnceLock<Version>,
    /// Held while the version is read, so that concurrent calls read it once.
    last_failure: Mutex<Option<FailedRead>>,
}

struct FailedRead {
    at: Instant,
    /// Message of the error if the login was rejected.
    rejected_login: Option<String>,
}

#[derive(Deserialize)]
struct AboutResponse {
    about: About,
}

#[derive(Deserialize)]
struct About {
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterSummaryResponse {
    cluster_summary: ClusterSummary,
}

#[derive(Deserialize)]
struct ClusterSummary {
    clustered: bool,
}

#[derive(Deserialize)]
struct ClusterResponse {
    cluster: Cluster,
}

#[derive(Deserialize)]
struct Cluster {
    nodes: Vec<ClusterNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterNode {
    node_id: Option<String>,
    status: Option<String>,
}

/// Longer than every version text of a real server, in bytes.
const MAX_VERSION_LEN: usize = 100;

impl NifiClient {
    /// The version of the NiFi server.
    ///
    /// Sends `GET /flow/about` once and remembers the answer for this client and
    /// its clones. After an error the next call asks again.
    ///
    /// Methods for endpoints that not every supported version has call this
    /// before they send the request. If the server is newer than every version
    /// this client knows, a warning is logged and the calls are made as usual.
    pub async fn server_version(&self) -> Result<Version, NifiError> {
        let cache = self.server_version_cache();
        if let Some(version) = cache.version.get() {
            return Ok(version.clone());
        }
        let started = Instant::now();
        let mut last_failure = cache.last_failure.lock().await;
        if let Some(version) = cache.version.get() {
            return Ok(version.clone());
        }
        match &*last_failure {
            // Someone else asked and failed while this call waited for the lock.
            Some(failure) if failure.at > started => {
                // Repeating a wrong password for every call could lock the account.
                if let Some(message) = &failure.rejected_login {
                    let message = message.clone();
                    return AuthSnafu { message }.fail();
                }
                // Ask without the lock. Otherwise the calls would fail one after
                // the other, and the last one would wait for all timeouts.
                drop(last_failure);
                self.read_server_version().await
            }
            _ => {
                let result = self.read_server_version().await;
                if let Err(error) = &result {
                    *last_failure = Some(FailedRead {
                        at: Instant::now(),
                        rejected_login: match error {
                            NifiError::Auth { message } => Some(message.clone()),
                            _ => None,
                        },
                    });
                }
                result
            }
        }
    }

    async fn read_server_version(&self) -> Result<Version, NifiError> {
        let response: AboutResponse = self.get("/flow/about", &[]).await?;
        let text = response.about.version;
        // The text ends up in logs, so a broken server must not fill them.
        let parsed = (text.len() <= MAX_VERSION_LEN).then(|| parse_version(&text));
        let Some(version) = parsed.flatten() else {
            let version = truncate_for_log(&text).escape_debug().to_string();
            return InvalidServerVersionSnafu { version }.fail();
        };
        let is_first = self
            .server_version_cache()
            .version
            .set(version.clone())
            .is_ok();
        if is_first && (version.major, version.minor) > NEWEST_KNOWN {
            let (major, minor) = NEWEST_KNOWN;
            tracing::warn!(
                server_version = %version,
                "NiFi is newer than {major}.{minor}, the newest version this client knows. \
                 Changed or removed API can cause errors."
            );
        }
        Ok(version)
    }

    /// The ID of the first cluster node with status `CONNECTED`, in the order NiFi
    /// lists them. `None` for a standalone server.
    ///
    /// This is not necessarily the primary node or the node that answers the
    /// requests. The result is not cached, because nodes come and go.
    pub async fn cluster_node_id(&self) -> Result<Option<String>, NifiError> {
        let summary: ClusterSummaryResponse = self.get("/flow/cluster/summary", &[]).await?;
        if !summary.cluster_summary.clustered {
            return Ok(None);
        }
        let response: ClusterResponse = self.get("/controller/cluster", &[]).await?;
        Ok(response
            .cluster
            .nodes
            .into_iter()
            .find(|node| node.status.as_deref() == Some("CONNECTED"))
            .and_then(|node| node.node_id))
    }

    /// Check that the server has an endpoint. `endpoint` is `"METHOD /path"`.
    ///
    /// Unused if the enabled features leave only endpoints that every version has.
    #[allow(dead_code)]
    pub(crate) async fn require_endpoint(
        &self,
        endpoint: &'static str,
        ranges: &[VersionRange],
    ) -> Result<(), NifiError> {
        let server_version = self.server_version().await?;
        if ranges.iter().any(|r| r.contains(&server_version)) {
            return Ok(());
        }
        UnsupportedEndpointSnafu {
            endpoint,
            server_version,
            available: describe(ranges),
        }
        .fail()
    }

    /// Check that the server knows a query parameter of an endpoint.
    pub(crate) async fn require_query_param(
        &self,
        endpoint: &'static str,
        param: &'static str,
        ranges: &[VersionRange],
    ) -> Result<(), NifiError> {
        let server_version = self.server_version().await?;
        if ranges.iter().any(|r| r.contains(&server_version)) {
            return Ok(());
        }
        UnsupportedQueryParamSnafu {
            endpoint,
            param,
            server_version,
            available: describe(ranges),
        }
        .fail()
    }
}

/// API that is newer than the enabled features does not exist.
///
/// ```compile_fail,E0599
/// # async fn example(client: nifi_rust_client::NifiClient) {
/// client.connectors();
/// # }
/// ```
#[cfg(all(doctest, not(feature = "nifi-2-9-0")))]
struct NewerApiDoesNotCompile;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::unwrap_in_result)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    const SINCE_2_9: &[VersionRange] = &[VersionRange {
        since: (2, 9),
        removed_in: None,
    }];
    const SINCE_2_10: &[VersionRange] = &[VersionRange {
        since: (2, 10),
        removed_in: None,
    }];
    const CAME_BACK: &[VersionRange] = &[
        VersionRange {
            since: (2, 6),
            removed_in: Some((2, 12)),
        },
        VersionRange {
            since: (2, 14),
            removed_in: None,
        },
    ];

    async fn client(version: &str) -> (MockServer, NifiClient) {
        let server = MockServer::start().await;
        Mock::given(path("/nifi-api/flow/about"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "about": { "version": version } })),
            )
            .mount(&server)
            .await;
        let client = crate::NifiClientBuilder::new(&server.uri())
            .unwrap()
            .build()
            .unwrap();
        (server, client)
    }

    #[tokio::test]
    async fn range_check() {
        for (ranges, version, supported) in [
            (SINCE_2_9, "2.8.0", false),
            (SINCE_2_9, "2.9.1", true),
            (SINCE_2_9, "2.9.0-SNAPSHOT", true),
            (SINCE_2_9, "2.14.0", true),
            (SINCE_2_10, "2.9.0", false),
            (CAME_BACK, "2.6.0", true),
            (CAME_BACK, "2.11.4", true),
            (CAME_BACK, "2.12.0", false),
            (CAME_BACK, "2.14.0", true),
        ] {
            let (_server, client) = client(version).await;
            let endpoint = client.require_endpoint("GET /x", ranges).await;
            let param = client.require_query_param("GET /x", "p", ranges).await;
            assert_eq!(endpoint.is_ok(), supported, "{version}");
            assert_eq!(param.is_ok(), supported, "{version}");
        }
    }

    #[tokio::test]
    async fn errors_name_the_versions_that_work() {
        let (_server, client) = client("2.12.0").await;
        let error = client.require_endpoint("GET /x", CAME_BACK).await;
        assert_eq!(
            error.unwrap_err().to_string(),
            "GET /x is not available in NiFi 2.12.0, only in 2.6 to 2.11, 2.14 or newer"
        );
        let error = client.require_query_param("GET /x", "p", CAME_BACK).await;
        assert_eq!(
            error.unwrap_err().to_string(),
            "Query parameter p of GET /x is not available in NiFi 2.12.0, \
             only in 2.6 to 2.11, 2.14 or newer"
        );
    }

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn newer_server_warns_once() {
        for (version, warnings) in [("2.99.0", 1), ("2.13.4", 0)] {
            let log = Log::default();
            let writer = log.clone();
            let _guard = tracing::subscriber::set_default(
                tracing_subscriber::fmt()
                    .with_max_level(tracing::Level::WARN)
                    .with_ansi(false)
                    .with_writer(move || writer.clone())
                    .finish(),
            );
            let (_server, client) = client(version).await;
            client.server_version().await.unwrap();
            client.server_version().await.unwrap();

            let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
            let lines: Vec<_> = text.lines().filter(|l| l.contains(version)).collect();
            assert_eq!(lines.len(), warnings, "{text}");
            assert!(lines.iter().all(|l| l.contains("2.13")), "{text}");
        }
    }
}
