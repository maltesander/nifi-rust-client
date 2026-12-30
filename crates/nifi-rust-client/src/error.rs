#![deny(missing_docs)]
use reqwest::StatusCode;
use snafu::Snafu;

// Status codes as `u16` constants, so they can be used in `match` arms.
const SC_UNAUTHORIZED: u16 = StatusCode::UNAUTHORIZED.as_u16();
const SC_FORBIDDEN: u16 = StatusCode::FORBIDDEN.as_u16();
const SC_NOT_FOUND: u16 = StatusCode::NOT_FOUND.as_u16();
const SC_CONFLICT: u16 = StatusCode::CONFLICT.as_u16();
const SC_REQUEST_TIMEOUT: u16 = StatusCode::REQUEST_TIMEOUT.as_u16();
const SC_TOO_MANY_REQUESTS: u16 = StatusCode::TOO_MANY_REQUESTS.as_u16();
const SC_SERVER_ERROR_RANGE: std::ops::RangeInclusive<u16> = 500..=599;

/// All errors that can be returned by the NiFi client.
///
/// The enum is `#[non_exhaustive]`, new variants may be added in future releases.
#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum NifiError {
    /// An underlying HTTP transport error from `reqwest`.
    #[snafu(display("HTTP request failed: {source}"))]
    Http {
        /// The underlying reqwest error.
        source: reqwest::Error,
    },

    /// The base URL provided to [`NifiClientBuilder`](crate::NifiClientBuilder) could not be parsed.
    #[snafu(display("Failed to parse NiFi base URL: {source}"))]
    InvalidBaseUrl {
        /// The underlying URL parse error.
        source: url::ParseError,
    },

    /// Authentication against the NiFi `/access/token` endpoint failed.
    #[snafu(display("Authentication failed: {message}"))]
    Auth {
        /// A description of why authentication failed.
        message: String,
    },

    /// A custom CA certificate or client certificate could not be loaded.
    #[snafu(display("Invalid CA certificate: {source}"))]
    InvalidCertificate {
        /// The underlying reqwest error.
        source: reqwest::Error,
    },

    /// The NiFi server returned HTTP 401: credentials are missing or expired.
    #[snafu(display("Unauthorized (401): {message}"))]
    Unauthorized {
        /// The error message returned by NiFi.
        message: String,
    },

    /// The NiFi server returned HTTP 403: the authenticated user lacks permission.
    #[snafu(display("Forbidden (403): {message}"))]
    Forbidden {
        /// The error message returned by NiFi.
        message: String,
    },

    /// The NiFi server returned HTTP 404: the requested resource does not exist.
    #[snafu(display("Not found (404): {message}"))]
    NotFound {
        /// The error message returned by NiFi.
        message: String,
    },

    /// The NiFi server returned HTTP 409: the request conflicts with current state.
    #[snafu(display("Conflict (409): {message}"))]
    Conflict {
        /// The error message returned by NiFi.
        message: String,
    },

    /// The NiFi server returned an unexpected non-2xx HTTP status code.
    #[snafu(display("NiFi API error (status {status}): {message}"))]
    Api {
        /// The HTTP status code.
        status: u16,
        /// The error message returned by NiFi.
        message: String,
    },

    /// The server reported a version that could not be read.
    #[snafu(display("Cannot read the NiFi version '{version}'"))]
    InvalidServerVersion {
        /// What the server reported.
        version: String,
    },

    /// The server does not have this endpoint. The request was not sent.
    #[snafu(display("{endpoint} is not available in NiFi {server_version}, only in {available}"))]
    EndpointNotAvailable {
        /// Method and path, for example `GET /connectors/{id}`.
        endpoint: String,
        /// Version of the server.
        server_version: semver::Version,
        /// The versions that have it, for example `2.9 or newer`.
        available: String,
    },

    /// The server does not know a query parameter that was set. The request was
    /// not sent.
    #[snafu(display(
        "Query parameter {param} of {endpoint} is not available in NiFi {server_version}, only in {available}"
    ))]
    QueryParamNotAvailable {
        /// Method and path, for example `GET /flow/metrics/{producer}`.
        endpoint: String,
        /// Name of the parameter in the URL.
        param: String,
        /// Version of the server.
        server_version: semver::Version,
        /// The versions that have it, for example `2.9 or newer`.
        available: String,
    },

    /// The detected NiFi version is not compiled into this client build.
    ///
    /// Enable the matching `nifi-x-y-z` feature flag or use the `dynamic` feature.
    #[snafu(display("NiFi version {detected} is not supported by this client build"))]
    UnsupportedVersion {
        /// The version string returned by the NiFi server.
        detected: String,
    },

    /// The requested endpoint does not exist in the active NiFi version.
    ///
    /// Occurs in dynamic mode when the server version predates a given endpoint.
    #[snafu(display("Endpoint {endpoint} is not available in NiFi {version}"))]
    UnsupportedEndpoint {
        /// The path of the unsupported endpoint.
        endpoint: String,
        /// The NiFi version that lacks the endpoint.
        version: String,
    },

    /// A response enum field contained a variant not known to this client build.
    ///
    /// Currently unused: the client never returns this error. Dynamic-mode DTOs
    /// keep unknown enum values as strings.
    #[snafu(display(
        "Enum variant '{variant}' of type '{type_name}' is not supported in NiFi {version}"
    ))]
    UnsupportedEnumVariant {
        /// The raw wire value of the unrecognised variant.
        variant: String,
        /// The Rust type name of the enum.
        type_name: String,
        /// The NiFi version that produced the variant.
        version: String,
    },

    /// A query parameter the caller set is not supported by the detected NiFi
    /// server version. Only returned in dynamic mode.
    #[snafu(display(
        "Query parameter '{param}' on endpoint '{endpoint}' is not supported in NiFi {detected_version} (supported in: {supported_in:?})"
    ))]
    UnsupportedQueryParam {
        /// `"METHOD /path"` form, e.g. `"GET /flow/metrics/{producer}"`.
        endpoint: &'static str,
        /// Wire name of the query parameter.
        param: &'static str,
        /// Version the server reported.
        detected_version: String,
        /// Versions in which this parameter is supported.
        supported_in: Vec<String>,
    },

    /// A required `Option<T>` field was absent when an end-user called
    /// [`RequireField::require`](crate::RequireField::require) or the
    /// [`require!`](crate::require) macro.
    ///
    /// Emitted when a caller asks for a value that the server did not
    /// populate (e.g. because the NiFi version predates the field, or the
    /// field is conditional-by-design).
    ///
    /// `path` contains whatever string the caller passed to `.require()`.
    /// When produced via the `require!` macro, it is a dotted path of
    /// identifiers (e.g. `"about.version"`).
    #[snafu(display("required field `{path}` was not populated"))]
    MissingField {
        /// Dotted path identifying the missing field.
        path: String,
    },

    /// A wait / poll operation exceeded its configured timeout.
    #[snafu(display("NiFi operation {operation} timed out"))]
    Timeout {
        /// A description of the operation that timed out.
        operation: String,
    },

    /// Invalid configuration was passed to [`NifiClientBuilder`](crate::NifiClientBuilder).
    ///
    /// Surfaced when a setter (e.g. `request_id_header`,
    /// `proxied_entities_chain`) receives a value that fails structural
    /// validation, instead of letting the failure manifest as a confusing
    /// runtime error on the first request.
    #[snafu(display("Invalid configuration: {message}"))]
    Configuration {
        /// A description of the misconfiguration and how to fix it.
        message: String,
    },
}

impl NifiError {
    /// Returns the HTTP status code if this is an API error variant.
    pub fn status_code(&self) -> Option<u16> {
        match self {
            Self::Unauthorized { .. } => Some(SC_UNAUTHORIZED),
            Self::Forbidden { .. } => Some(SC_FORBIDDEN),
            Self::NotFound { .. } => Some(SC_NOT_FOUND),
            Self::Conflict { .. } => Some(SC_CONFLICT),
            Self::Api { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// The server's message, for errors created from an HTTP status.
    pub(crate) fn message(&self) -> Option<&str> {
        match self {
            Self::Unauthorized { message }
            | Self::Forbidden { message }
            | Self::NotFound { message }
            | Self::Conflict { message }
            | Self::Api { message, .. } => Some(message),
            _ => None,
        }
    }

    /// True if the failure is likely transient, so the same call may succeed later.
    ///
    /// This covers transport errors and the statuses 408, 429 and 5xx. It does
    /// not cover responses that are not valid JSON for the expected type, or
    /// requests that could not be built, because those fail the same way again.
    ///
    /// The method does not know which request failed. Before repeating a `POST`
    /// yourself, consider that NiFi may already have processed it. See
    /// [`RetryPolicy`](crate::config::retry::RetryPolicy) for the rule the client
    /// applies.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Http { source } => !source.is_builder() && !is_json_error(source),
            Self::Api { status, .. } => {
                *status == SC_REQUEST_TIMEOUT
                    || *status == SC_TOO_MANY_REQUESTS
                    || SC_SERVER_ERROR_RANGE.contains(status)
            }
            _ => false,
        }
    }
}

/// True if the response body arrived but did not match the expected JSON type.
///
/// `reqwest::Error::is_decode` alone is too broad, it also covers bodies that
/// were cut off by a connection error.
fn is_json_error(error: &reqwest::Error) -> bool {
    std::error::Error::source(error).is_some_and(|s| s.is::<serde_json::Error>())
}

/// Create the appropriate typed error from an HTTP status code and message.
///
/// Used by all HTTP helpers in `client.rs` to map response status codes
/// to typed error variants.
pub(crate) fn api_error(status: u16, message: String) -> NifiError {
    match status {
        SC_UNAUTHORIZED => NifiError::Unauthorized { message },
        SC_FORBIDDEN => NifiError::Forbidden { message },
        SC_NOT_FOUND => NifiError::NotFound { message },
        SC_CONFLICT => NifiError::Conflict { message },
        _ => NifiError::Api { status, message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_field_variant_exists_and_is_not_retryable() {
        let err = NifiError::MissingField {
            path: "about.version".to_string(),
        };
        assert!(!err.is_retryable());
        assert_eq!(err.status_code(), None);
        assert_eq!(
            err.to_string(),
            "required field `about.version` was not populated"
        );
    }

    #[test]
    fn unsupported_query_param_variant_renders() {
        let err = NifiError::UnsupportedQueryParam {
            endpoint: "GET /flow/metrics/{producer}",
            param: "registries",
            detected_version: "2.6.0".to_string(),
            supported_in: vec!["2.8.0".to_string(), "2.9.0".to_string()],
        };
        assert!(!err.is_retryable());
        assert_eq!(err.status_code(), None);
        let msg = err.to_string();
        assert!(msg.contains("registries"));
        assert!(msg.contains("2.6.0"));
    }
}
