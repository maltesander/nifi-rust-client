#![deny(missing_docs)]
use std::sync::Arc;

use reqwest::header::{CONTENT_TYPE, HeaderName};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, RequestBuilder, Response, ResponseBuilderExt as _, StatusCode};
use serde::de::DeserializeOwned;
use snafu::ResultExt as _;
use tokio::sync::RwLock;
use url::Url;

use crate::NifiError;
use crate::config::auth::AuthProvider;
use crate::error::{AuthSnafu, HttpSnafu, ResponseTooLargeSnafu, api_error};
use crate::url::{Redacted, has_dot_segment};

/// `application/octet-stream` MIME type for binary upload bodies.
const APPLICATION_OCTET_STREAM: &str = "application/octet-stream";

/// Header that tells NiFi which user a trusted proxy acts for.
const PROXIED_ENTITIES_CHAIN: HeaderName = HeaderName::from_static("x-proxiedentitieschain");

/// The bearer token. Sharing one allocation avoids plaintext copies, and the
/// string is wiped when the last reference drops. Every new token gets a new
/// `Arc`, so `Arc::ptr_eq` tells whether the token was replaced.
type TokenHandle = Arc<zeroize::Zeroizing<String>>;

/// The last token refresh that failed because the credentials were rejected.
struct FailedLogin {
    at: tokio::time::Instant,
    message: String,
}

/// Client for the Apache NiFi REST API.
pub struct NifiClient {
    base_url: Url,
    http: Client,
    token: Arc<RwLock<Option<TokenHandle>>>,
    auth_provider: Option<Arc<dyn AuthProvider>>,
    proxied_entities_chain: Option<String>,
    retry_policy: Option<crate::config::retry::RetryPolicy>,
    request_id_header: Option<String>,
    has_client_identity: bool,
    max_response_size: u64,
    auth_lock: Arc<tokio::sync::Mutex<Option<FailedLogin>>>,
    server_version: Arc<crate::version::ServerVersion>,
}

impl Clone for NifiClient {
    fn clone(&self) -> Self {
        Self {
            base_url: self.base_url.clone(),
            http: self.http.clone(),
            token: Arc::clone(&self.token),
            auth_provider: self.auth_provider.clone(),
            proxied_entities_chain: self.proxied_entities_chain.clone(),
            retry_policy: self.retry_policy.clone(),
            request_id_header: self.request_id_header.clone(),
            has_client_identity: self.has_client_identity,
            max_response_size: self.max_response_size,
            auth_lock: Arc::clone(&self.auth_lock),
            server_version: Arc::clone(&self.server_version),
        }
    }
}

impl std::fmt::Debug for NifiClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NifiClient")
            .field("base_url", &Redacted(&self.base_url))
            .field(
                "auth_provider",
                &self.auth_provider.as_ref().map(|c| format!("{c:?}")),
            )
            .field("proxied_entities_chain", &self.proxied_entities_chain)
            .field("retry_policy", &self.retry_policy)
            .field("request_id_header", &self.request_id_header)
            .finish_non_exhaustive()
    }
}

impl NifiClient {
    /// Construct a client from pre-built parts. Used by [`crate::NifiClientBuilder`].
    #[allow(clippy::too_many_arguments)] // one caller
    pub(crate) fn from_parts(
        base_url: Url,
        http: Client,
        auth_provider: Option<Arc<dyn AuthProvider>>,
        proxied_entities_chain: Option<String>,
        retry_policy: Option<crate::config::retry::RetryPolicy>,
        request_id_header: Option<String>,
        has_client_identity: bool,
        max_response_size: u64,
    ) -> Self {
        Self {
            base_url,
            http,
            token: Arc::new(RwLock::new(None)),
            auth_provider,
            proxied_entities_chain,
            retry_policy,
            request_id_header,
            has_client_identity,
            max_response_size,
            auth_lock: Arc::new(tokio::sync::Mutex::new(None)),
            server_version: Arc::default(),
        }
    }

    pub(crate) fn server_version_cache(&self) -> &crate::version::ServerVersion {
        &self.server_version
    }

    /// Return the current bearer token, if one has been set.
    ///
    /// The token is a NiFi-issued JWT. The returned [`zeroize::Zeroizing`] is a
    /// copy that is wiped from memory when it drops. If you copy the string out of
    /// it, wiping that copy is up to you.
    pub async fn token(&self) -> Option<zeroize::Zeroizing<String>> {
        self.token
            .read()
            .await
            .as_ref()
            .map(|t| zeroize::Zeroizing::new(t.as_str().to_owned()))
    }

    /// The current token, without copying it.
    pub(crate) async fn token_handle(&self) -> Option<TokenHandle> {
        self.token.read().await.as_ref().map(Arc::clone)
    }

    /// Restore a previously obtained bearer token.
    ///
    /// Useful for CLI tools that persist the token in a file between sessions.
    /// Accepts a `String` or a [`zeroize::Zeroizing<String>`].
    ///
    /// If the token has expired, the next API call will return
    /// [`NifiError::Unauthorized`]; re-call [`login`][Self::login]
    /// to obtain a fresh one.
    pub async fn set_token(&self, token: impl Into<zeroize::Zeroizing<String>>) {
        let zeroizing: zeroize::Zeroizing<String> = token.into();
        *self.token.write().await = Some(Arc::new(zeroizing));
    }

    /// Invalidate the current bearer token and clear it from the client.
    ///
    /// Sends `DELETE /nifi-api/access/logout` to invalidate the token server-side,
    /// then clears the local token unconditionally so that subsequent requests are
    /// not sent with a stale credential.
    ///
    /// If the server returns an error (e.g. `401` because the token had already
    /// expired) the local token is still cleared and the error is returned to the
    /// caller.
    #[tracing::instrument(skip(self), fields(request_id = tracing::field::Empty))]
    pub async fn logout(&self) -> Result<(), NifiError> {
        let result = self
            .send(&Call::new(Method::DELETE, "/access/logout", &[]), no_body)
            .await
            .map(|_| ());
        *self.token.write().await = None;
        if result.is_ok() {
            tracing::info!("NiFi logout successful");
        }
        result
    }

    /// Authenticate with NiFi using single-user credentials.
    ///
    /// Obtains a JWT token from `/nifi-api/access/token` and stores it on the
    /// client for all subsequent requests.
    ///
    /// # Token lifetime and expiry
    ///
    /// NiFi tokens last at most 12 hours. For LDAP and Kerberos logins the server
    /// can shorten this with `Authentication Expiration` in
    /// `login-identity-providers.xml`. Once expired, any API call returns [`NifiError::Unauthorized`]. Configure an
    /// [`AuthProvider`] on the builder to enable
    /// automatic token refresh on 401 responses.
    ///
    /// # Errors
    ///
    /// Rejected credentials are reported as [`NifiError::Auth`]. If NiFi is
    /// temporarily unable to answer (408, 429 or 5xx), the error is
    /// [`NifiError::Api`] with that status, which is
    /// [retryable](NifiError::is_retryable).
    #[tracing::instrument(skip(self, username, password), fields(request_id = tracing::field::Empty))]
    pub async fn login(&self, username: &str, password: &str) -> Result<(), NifiError> {
        let method = Method::POST;
        tracing::debug!(method = %method, path = "/access/token", "NiFi API request");
        let url = self.api_url("/access/token");
        let req = self.apply_request_id(self.http.post(url));
        let resp = req
            .form(&[("username", username), ("password", password)])
            .send()
            .await
            .context(HttpSnafu)?;

        let resp = match check_status(&method, "/access/token", false, resp).await {
            Ok(resp) => resp,
            Err(error) if error.is_retryable() => return Err(error),
            Err(error) => {
                let message = error.message().unwrap_or_default().to_owned();
                return AuthSnafu { message }.fail();
            }
        };

        let token = read_limited(resp).await.context(HttpSnafu)?;
        *self.token.write().await = Some(Arc::new(zeroize::Zeroizing::new(token)));
        tracing::info!("NiFi login successful for {username}");
        Ok(())
    }

    /// Authenticate using the configured [`AuthProvider`].
    ///
    /// Returns [`NifiError::Auth`] if no auth provider has been configured.
    #[tracing::instrument(skip(self), fields(request_id = tracing::field::Empty))]
    pub async fn authenticate(&self) -> Result<(), NifiError> {
        let provider = self.auth_provider.as_ref().ok_or_else(|| NifiError::Auth {
            message: "no auth provider configured".to_string(),
        })?;
        provider.authenticate(self).await
    }

    // ── Auth-retry wrapper ────────────────────────────────────────────────────

    /// Execute `f`. If it returns `NifiError::Unauthorized` and an auth provider is
    /// configured, refresh the token and execute `f` once more.
    ///
    /// When several requests fail with 401 at once, only the first one to take the
    /// lock refreshes the token. The others see that the token changed and just
    /// repeat their request. If the credentials were rejected, the others return
    /// the same error instead of trying them again.
    async fn with_auth_retry<T, F, Fut>(&self, f: F) -> Result<T, NifiError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<T, NifiError>>,
    {
        let token_before = self.token_handle().await;
        let started = tokio::time::Instant::now();

        match f().await {
            Err(NifiError::Unauthorized { .. }) if self.auth_provider.is_some() => {
                let mut last_failure = self.auth_lock.lock().await;
                let token_now = self.token_handle().await;
                if token_handle_eq(&token_before, &token_now) {
                    // Someone else tried while this request was running. Repeating a
                    // wrong password for every request could lock the account.
                    if let Some(failure) = &*last_failure
                        && failure.at > started
                    {
                        return AuthSnafu {
                            message: failure.message.clone(),
                        }
                        .fail();
                    }
                    tracing::info!("received 401, refreshing token via auth provider");
                    let result = self.authenticate().await;
                    if let Err(NifiError::Auth { message }) = &result {
                        *last_failure = Some(FailedLogin {
                            at: tokio::time::Instant::now(),
                            message: message.clone(),
                        });
                    }
                    result?;
                } else {
                    tracing::debug!("token already refreshed by concurrent task, skipping re-auth");
                }
                // Release the lock first, so repeated requests can run in parallel.
                drop(last_failure);
                f().await
            }
            other => other,
        }
    }

    // ── Transient-error retry wrapper ──────────────────────────────────────────

    /// Execute `f`, repeating it with backoff as the configured
    /// [`RetryPolicy`](crate::config::retry::RetryPolicy) allows for `method`.
    /// Each attempt includes the token refresh of [`Self::with_auth_retry`].
    async fn with_retry<T, F, Fut>(&self, method: &Method, f: F) -> Result<T, NifiError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<T, NifiError>>,
    {
        let mut attempt = 0;
        loop {
            let error = match self.with_auth_retry(&f).await {
                Ok(value) => return Ok(value),
                Err(error) => error,
            };
            let Some(policy) = &self.retry_policy else {
                return Err(error);
            };
            if attempt >= policy.max_retries || !may_retry(method, &error) {
                return Err(error);
            }
            let backoff = policy.backoff_for(attempt);
            attempt += 1;
            tracing::warn!(
                attempt,
                backoff_ms = backoff.as_millis() as u64,
                %error,
                "transient error, retrying"
            );
            tokio::time::sleep(backoff).await;
        }
    }

    // ── Request plumbing ──────────────────────────────────────────────────────

    /// Run one API call: send it, retry as configured, and read the response.
    ///
    /// `body` attaches the request body and `read` consumes the successful
    /// response. Both run once per attempt.
    #[tracing::instrument(
        name = "nifi_request",
        skip_all,
        fields(method = %call.method, path = call.path, request_id = tracing::field::Empty)
    )]
    async fn execute<T, Fut>(
        &self,
        call: Call<'_>,
        body: impl Fn(RequestBuilder) -> RequestBuilder,
        read: impl Fn(Response, u64) -> Fut,
    ) -> Result<T, NifiError>
    where
        Fut: Future<Output = Result<T, NifiError>>,
    {
        self.with_retry(&call.method, || async {
            let resp = self.send(&call, &body).await?;
            read(resp, self.max_response_size).await
        })
        .await
    }

    /// Send a single attempt of `call` and turn error statuses into errors.
    async fn send(
        &self,
        call: &Call<'_>,
        body: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response, NifiError> {
        if has_dot_segment(call.path) {
            return Err(NifiError::Configuration {
                message: format!("path parameters must not be `.` or `..`: {}", call.path),
            });
        }
        let mut req = self
            .http
            .request(call.method.clone(), self.api_url(call.path));
        if !call.query.is_empty() {
            req = req.query(call.query);
        }
        let mut req = self.build_request(&call.method, call.path, req).await;
        for (name, value) in call.headers {
            req = req.header(*name, *value);
        }
        let resp = body(req).send().await.context(HttpSnafu)?;
        check_status(&call.method, call.path, call.accept_found, resp).await
    }

    /// Attach a fresh UUIDv4 in the configured request-id header and record it on
    /// the current span. Does nothing if no header is configured.
    ///
    /// The current span must declare a `request_id` field.
    fn apply_request_id(&self, req: RequestBuilder) -> RequestBuilder {
        let Some(header) = self.request_id_header.as_deref() else {
            return req;
        };
        let id = uuid::Uuid::new_v4().to_string();
        tracing::Span::current().record("request_id", id.as_str());
        req.header(header, id)
    }

    /// Add the headers common to all requests and log the request.
    ///
    /// This emits the only request-side debug event per attempt.
    async fn build_request(
        &self,
        method: &Method,
        path: &str,
        req: RequestBuilder,
    ) -> RequestBuilder {
        let req = self.apply_request_id(req);
        tracing::debug!(method = %method, path, "NiFi API request");

        let guard = self.token.read().await;
        let mut req = match guard.as_ref() {
            Some(token) => req.bearer_auth(token.as_str()),
            None => {
                // With mTLS the client certificate authenticates the request.
                if !self.has_client_identity {
                    tracing::warn!(
                        "sending NiFi API request without a bearer token, call login() first"
                    );
                }
                req
            }
        };
        if let Some(chain) = &self.proxied_entities_chain {
            req = req.header(PROXIED_ENTITIES_CHAIN, chain);
        }
        req
    }

    pub(crate) fn api_url(&self, path: &str) -> Url {
        let mut url = self.base_url.clone();
        url.set_path(&format!("/nifi-api{path}"));
        url
    }
}

/// The fixed parts of one API request, shared by every attempt.
struct Call<'a> {
    method: Method,
    path: &'a str,
    headers: &'a [(&'a str, &'a str)],
    query: &'a [(&'a str, String)],
    /// Treat a 302 response as success, see [`NifiClient::get_void`].
    accept_found: bool,
}

impl<'a> Call<'a> {
    fn new(method: Method, path: &'a str, headers: &'a [(&'a str, &'a str)]) -> Self {
        Self {
            method,
            path,
            headers,
            query: &[],
            accept_found: false,
        }
    }

    fn query(mut self, query: &'a [(&'a str, String)]) -> Self {
        self.query = query;
        self
    }

    fn accept_found(mut self) -> Self {
        self.accept_found = true;
        self
    }
}

// Request bodies, passed to `NifiClient::execute` as builder functions so that
// every retry attempt gets a fresh body.

fn no_body(req: RequestBuilder) -> RequestBuilder {
    req
}

fn octet_stream(data: &bytes::Bytes) -> impl Fn(RequestBuilder) -> RequestBuilder {
    move |req| {
        req.header(CONTENT_TYPE, APPLICATION_OCTET_STREAM)
            .body(data.clone())
    }
}

/// A multipart form with the text fields first, then a part named `file`.
/// reqwest sets the `Content-Type` header, including the boundary.
fn multipart(
    text_fields: &[(&str, String)],
    filename: &str,
    data: &bytes::Bytes,
) -> impl Fn(RequestBuilder) -> RequestBuilder {
    move |req| {
        let mut form = Form::new();
        for (name, value) in text_fields {
            form = form.text((*name).to_string(), value.clone());
        }
        let part = Part::stream_with_length(data.clone(), data.len() as u64)
            .file_name(filename.to_string());
        req.multipart(form.part("file", part))
    }
}

// Response readers, passed to `NifiClient::execute` with the limit from
// `NifiClientBuilder::max_response_size`. Binary content has no limit.

async fn discard(_: Response, _limit: u64) -> Result<(), NifiError> {
    Ok(())
}

async fn read_json<T: DeserializeOwned>(resp: Response, limit: u64) -> Result<T, NifiError> {
    let resp = receive(resp, limit).await?;
    resp.json().await.context(HttpSnafu)
}

async fn read_text(resp: Response, limit: u64) -> Result<String, NifiError> {
    let resp = receive(resp, limit).await?;
    resp.text().await.context(HttpSnafu)
}

/// Receive the whole body, at most `limit` bytes, and return the same response with
/// the body in memory.
async fn receive(mut resp: Response, limit: u64) -> Result<Response, NifiError> {
    if resp.content_length().is_some_and(|length| length > limit) {
        return ResponseTooLargeSnafu { limit }.fail();
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.context(HttpSnafu)? {
        if (body.len() + chunk.len()) as u64 > limit {
            return ResponseTooLargeSnafu { limit }.fail();
        }
        body.extend_from_slice(&chunk);
    }
    // Keep what reqwest reads later: the headers name the charset, and the URL is
    // part of error messages.
    let (mut parts, ()) = http::Response::builder()
        .url(resp.url().clone())
        .body(())
        .unwrap_or_default()
        .into_parts();
    parts.headers = std::mem::take(resp.headers_mut());
    Ok(http::Response::from_parts(parts, body).into())
}

async fn read_bytes(resp: Response, _limit: u64) -> Result<Vec<u8>, NifiError> {
    Ok(resp.bytes().await.context(HttpSnafu)?.to_vec())
}

async fn read_stream(resp: Response, _limit: u64) -> Result<crate::BytesStream, NifiError> {
    use futures_util::TryStreamExt as _;
    let stream = resp
        .bytes_stream()
        .map_err(|source| NifiError::Http { source });
    Ok(Box::pin(stream))
}

/// HTTP helpers called by the generated endpoint methods.
///
/// The generator picks a helper from the HTTP method, body kind, response kind
/// and presence of query parameters. Some combinations occur in no current
/// NiFi spec, so `dead_code` is allowed for the whole block.
#[allow(dead_code)]
impl NifiClient {
    /// GET with a JSON response.
    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers),
            no_body,
            read_json,
        )
        .await
    }

    /// GET with query parameters and a JSON response.
    pub(crate) async fn get_with_query<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        query: &[(&str, String)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers).query(query),
            no_body,
            read_json,
        )
        .await
    }

    /// GET that ignores the response body.
    ///
    /// Also accepts a 302, which NiFi returns for `GET /access/logout/complete`.
    /// reqwest follows redirects by default, so the 302 is only visible here when
    /// it has no `Location` header. Otherwise the status of the redirect target
    /// decides.
    pub(crate) async fn get_void(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers).accept_found(),
            no_body,
            discard,
        )
        .await
    }

    /// Like [`Self::get_void`], with query parameters.
    pub(crate) async fn get_void_with_query(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        query: &[(&str, String)],
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers)
                .query(query)
                .accept_found(),
            no_body,
            discard,
        )
        .await
    }

    /// GET with a `text/plain` response.
    pub(crate) async fn get_text(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<String, NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers),
            no_body,
            read_text,
        )
        .await
    }

    /// GET with a binary response, buffered in memory.
    pub(crate) async fn get_bytes(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<Vec<u8>, NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers),
            no_body,
            read_bytes,
        )
        .await
    }

    /// GET with query parameters and a buffered binary response.
    pub(crate) async fn get_bytes_with_query(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        query: &[(&str, String)],
    ) -> Result<Vec<u8>, NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers).query(query),
            no_body,
            read_bytes,
        )
        .await
    }

    /// GET with a binary response, returned as a stream of chunks.
    ///
    /// Authentication and transient retries apply until the response status has
    /// been accepted. Errors while the body is streaming go to the caller and are
    /// not retried.
    pub(crate) async fn get_bytes_stream(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<crate::BytesStream, NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers),
            no_body,
            read_stream,
        )
        .await
    }

    /// Like [`Self::get_bytes_stream`], with query parameters.
    pub(crate) async fn get_bytes_stream_with_query(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        query: &[(&str, String)],
    ) -> Result<crate::BytesStream, NifiError> {
        self.execute(
            Call::new(Method::GET, path, extra_headers).query(query),
            no_body,
            read_stream,
        )
        .await
    }

    /// POST with a JSON body and a JSON response.
    pub(crate) async fn post<B: serde::Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            |req| req.json(body),
            read_json,
        )
        .await
    }

    /// POST with a JSON body, query parameters and a JSON response.
    pub(crate) async fn post_with_query<B: serde::Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
        query: &[(&str, String)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers).query(query),
            |req| req.json(body),
            read_json,
        )
        .await
    }

    /// POST with a JSON body that ignores the response body.
    pub(crate) async fn post_void<B: serde::Serialize>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            |req| req.json(body),
            discard,
        )
        .await
    }

    /// POST with a JSON body and query parameters that ignores the response body.
    pub(crate) async fn post_void_with_query<B: serde::Serialize>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
        query: &[(&str, String)],
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers).query(query),
            |req| req.json(body),
            discard,
        )
        .await
    }

    /// POST without a body, with a JSON response.
    pub(crate) async fn post_no_body<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            no_body,
            read_json,
        )
        .await
    }

    /// POST without a body that ignores the response body.
    pub(crate) async fn post_void_no_body(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            no_body,
            discard,
        )
        .await
    }

    /// POST with a JSON body and a `text/plain` response.
    pub(crate) async fn post_returning_text<B: serde::Serialize>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
    ) -> Result<String, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            |req| req.json(body),
            read_text,
        )
        .await
    }

    /// POST with a binary body and a JSON response.
    pub(crate) async fn post_octet_stream<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        data: bytes::Bytes,
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            octet_stream(&data),
            read_json,
        )
        .await
    }

    /// POST with a binary body that ignores the response body.
    pub(crate) async fn post_void_octet_stream(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        data: bytes::Bytes,
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            octet_stream(&data),
            discard,
        )
        .await
    }

    /// POST with a binary body and a `text/plain` response.
    pub(crate) async fn post_octet_stream_returning_text(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        data: bytes::Bytes,
    ) -> Result<String, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            octet_stream(&data),
            read_text,
        )
        .await
    }

    /// POST of one file as `multipart/form-data`, with a JSON response.
    pub(crate) async fn post_multipart<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        filename: &str,
        data: bytes::Bytes,
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            multipart(&[], filename, &data),
            read_json,
        )
        .await
    }

    /// Like [`Self::post_multipart`], with text fields sent before the file part.
    pub(crate) async fn post_multipart_with_fields<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        text_fields: &[(&str, String)],
        filename: &str,
        data: bytes::Bytes,
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            multipart(text_fields, filename, &data),
            read_json,
        )
        .await
    }

    /// Like [`Self::post_multipart`], ignoring the response body.
    pub(crate) async fn post_void_multipart(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        filename: &str,
        data: bytes::Bytes,
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::POST, path, extra_headers),
            multipart(&[], filename, &data),
            discard,
        )
        .await
    }

    /// PUT with a JSON body and a JSON response.
    pub(crate) async fn put<B: serde::Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::PUT, path, extra_headers),
            |req| req.json(body),
            read_json,
        )
        .await
    }

    /// PUT with a JSON body, query parameters and a JSON response.
    pub(crate) async fn put_with_query<B: serde::Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
        query: &[(&str, String)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::PUT, path, extra_headers).query(query),
            |req| req.json(body),
            read_json,
        )
        .await
    }

    /// PUT with a JSON body that ignores the response body.
    pub(crate) async fn put_void<B: serde::Serialize>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &B,
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::PUT, path, extra_headers),
            |req| req.json(body),
            discard,
        )
        .await
    }

    /// PUT without a body, with a JSON response.
    pub(crate) async fn put_no_body<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::PUT, path, extra_headers),
            no_body,
            read_json,
        )
        .await
    }

    /// PUT without a body that ignores the response body.
    pub(crate) async fn put_void_no_body(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::PUT, path, extra_headers),
            no_body,
            discard,
        )
        .await
    }

    /// DELETE that ignores the response body.
    pub(crate) async fn delete(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::DELETE, path, extra_headers),
            no_body,
            discard,
        )
        .await
    }

    /// DELETE with query parameters that ignores the response body.
    pub(crate) async fn delete_with_query(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        query: &[(&str, String)],
    ) -> Result<(), NifiError> {
        self.execute(
            Call::new(Method::DELETE, path, extra_headers).query(query),
            no_body,
            discard,
        )
        .await
    }

    /// DELETE with a JSON response.
    pub(crate) async fn delete_returning<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::DELETE, path, extra_headers),
            no_body,
            read_json,
        )
        .await
    }

    /// DELETE with query parameters and a JSON response.
    pub(crate) async fn delete_returning_with_query<T: DeserializeOwned>(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        query: &[(&str, String)],
    ) -> Result<T, NifiError> {
        self.execute(
            Call::new(Method::DELETE, path, extra_headers).query(query),
            no_body,
            read_json,
        )
        .await
    }
}

/// Whether the retry policy may repeat a request that failed with `error`.
///
/// A `POST` is repeated only if NiFi has not processed it, because a second one
/// could create a second component.
fn may_retry(method: &Method, error: &NifiError) -> bool {
    if !error.is_retryable() {
        return false;
    }
    if method != Method::POST {
        return true;
    }
    match error {
        NifiError::Http { source } => source.is_connect(),
        NifiError::Api { status, .. } => {
            *status == StatusCode::TOO_MANY_REQUESTS || *status == StatusCode::SERVICE_UNAVAILABLE
        }
        _ => false,
    }
}

/// True if both snapshots hold the same token, that is no refresh happened in
/// between.
fn token_handle_eq(a: &Option<TokenHandle>, b: &Option<TokenHandle>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Pass successful responses through and turn everything else into an error.
///
/// The error keeps the full message. Log lines carry a shortened one, because a
/// proxy may answer with a large HTML page.
async fn check_status(
    method: &Method,
    path: &str,
    accept_found: bool,
    resp: Response,
) -> Result<Response, NifiError> {
    let status = resp.status();
    tracing::debug!(method = %method, path, status = status.as_u16(), "NiFi API response");
    if status.is_success() || (accept_found && status == StatusCode::FOUND) {
        return Ok(resp);
    }
    if status.is_redirection() {
        let location = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
            .unwrap_or_default();
        let message = format!(
            "the server redirects to '{location}', but redirects are not followed; \
             check the base URL"
        );
        tracing::warn!(method = %method, path, status = status.as_u16(), message = %truncate_for_log(&message), "NiFi API error");
        return Err(api_error(status.as_u16(), message));
    }
    let body = read_limited(resp)
        .await
        .unwrap_or_else(|_| status.to_string());
    let logged_body = truncate_for_log(&body);
    tracing::debug!(method = %method, path, status = status.as_u16(), body = %logged_body, "NiFi API raw error body");
    let message = extract_error_message(&body);
    tracing::warn!(method = %method, path, status = status.as_u16(), message = %truncate_for_log(&message), "NiFi API error");
    Err(api_error(status.as_u16(), message))
}

/// Read at most 1 MiB of a body as text and ignore the rest.
///
/// For error messages and tokens, which are small. Without a limit, a broken
/// server could fill the memory.
async fn read_limited(mut resp: Response) -> reqwest::Result<String> {
    const MAX: usize = 1024 * 1024;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        let room = MAX - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if body.len() == MAX {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// Shorten a response body for logging.
///
/// Bodies are normally small, but a proxy can answer with a large HTML page. The
/// result has at most 256 bytes of the body plus a note with the full size.
pub(crate) fn truncate_for_log(body: &str) -> std::borrow::Cow<'_, str> {
    const MAX: usize = 256;
    if body.len() <= MAX {
        return std::borrow::Cow::Borrowed(body);
    }
    // Do not cut inside a UTF-8 character.
    let mut cut = MAX;
    while cut > 0 && !body.is_char_boundary(cut) {
        cut -= 1;
    }
    std::borrow::Cow::Owned(format!(
        "{} ... (truncated, {} bytes)",
        &body[..cut],
        body.len()
    ))
}

/// Extract a human-readable message from a NiFi error response body.
///
/// Returns the top-level `"message"` string if the body is a JSON object that has
/// one, otherwise the whole body.
pub fn extract_error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.as_object()
                .and_then(|o| o.get("message"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.to_owned())
}

#[cfg(test)]
mod tests {
    /// Clients with a certificate need no bearer token, so its absence is normal.
    #[tokio::test]
    async fn client_identity_silences_the_missing_token_warning() {
        use std::sync::{Arc, Mutex};

        struct CountWarnings(Arc<Mutex<u32>>);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CountWarnings {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _: tracing_subscriber::layer::Context<'_, S>,
            ) {
                if *event.metadata().level() == tracing::Level::WARN {
                    *self.0.lock().unwrap() += 1;
                }
            }
        }

        for (has_client_identity, expected) in [(true, 0), (false, 1)] {
            use tracing_subscriber::layer::SubscriberExt as _;
            let warnings = Arc::new(Mutex::new(0));
            let subscriber =
                tracing_subscriber::registry().with(CountWarnings(Arc::clone(&warnings)));
            let _guard = tracing::subscriber::set_default(subscriber);

            let http = reqwest::Client::new();
            let client = super::NifiClient::from_parts(
                url::Url::parse("https://nifi.example").unwrap(),
                http.clone(),
                None,
                None,
                None,
                None,
                has_client_identity,
                u64::MAX,
            );
            let req = http.get("https://nifi.example");
            let _ = client.build_request(&super::Method::GET, "/", req).await;
            assert_eq!(*warnings.lock().unwrap(), expected);
        }
    }

    /// Upload helpers clone the body for every retry, which must not copy the data.
    #[test]
    fn bytes_clone_is_refcount_only() {
        use bytes::Bytes;
        let data = Bytes::from(vec![0u8; 1024]);
        let before = data.len();
        let clone1 = data.clone();
        let clone2 = data.clone();
        assert_eq!(clone1.len(), before);
        assert_eq!(clone2.len(), before);
        assert_eq!(
            data.as_ptr(),
            clone1.as_ptr(),
            "Bytes::clone should share buffer"
        );
        assert_eq!(
            data.as_ptr(),
            clone2.as_ptr(),
            "Bytes::clone should share buffer"
        );
    }

    /// Snapshots of one token compare equal, a new token compares different.
    #[tokio::test]
    async fn token_handle_uses_arc_ptr_eq() {
        use std::sync::Arc;

        let client = crate::NifiClientBuilder::new("https://nifi.example")
            .expect("valid base url")
            .build()
            .expect("client builds without network");

        client.set_token("alpha".to_string()).await;
        let h1 = client.token_handle().await;
        let h2 = client.token_handle().await;
        match (&h1, &h2) {
            (Some(a), Some(b)) => assert!(
                Arc::ptr_eq(a, b),
                "two snapshots of the same token must be ptr-equal"
            ),
            _ => panic!("expected Some/Some after set_token"),
        }

        // Rotate the token: ptr_eq with the pre-rotation handle must fail.
        client.set_token("beta".to_string()).await;
        let h3 = client.token_handle().await;
        match (&h1, &h3) {
            (Some(a), Some(b)) => assert!(
                !Arc::ptr_eq(a, b),
                "rotated token must NOT be ptr-equal to the pre-rotation handle"
            ),
            _ => panic!("expected Some/Some after rotation"),
        }

        // None/None handles compare equal via the helper.
        assert!(super::token_handle_eq(&None, &None));
        assert!(!super::token_handle_eq(&None, &h3));
        assert!(!super::token_handle_eq(&h1, &h3));
        assert!(super::token_handle_eq(&h1, &h2));
    }

    /// `token()` must return a type that wipes its contents on drop.
    #[tokio::test]
    async fn token_returns_zeroizing_wrapper() {
        let client = crate::NifiClientBuilder::new("https://nifi.example")
            .expect("valid base url")
            .build()
            .expect("client builds without network");

        client.set_token("alpha".to_string()).await;
        let token = client.token().await.expect("set_token then token");
        assert_eq!(token.as_str(), "alpha");
        // Compile-time assertion: the public return type is Zeroizing<String>.
        let _: zeroize::Zeroizing<String> = token;
    }

    /// `set_token` accepts a plain and an already wrapped string.
    #[tokio::test]
    async fn set_token_accepts_string_or_zeroizing() {
        let client = crate::NifiClientBuilder::new("https://nifi.example")
            .expect("valid base url")
            .build()
            .expect("client builds without network");

        client.set_token("from_string".to_string()).await;
        assert_eq!(
            client.token().await.as_deref().map(String::as_str),
            Some("from_string")
        );

        client
            .set_token(zeroize::Zeroizing::new("from_zeroizing".to_string()))
            .await;
        assert_eq!(
            client.token().await.as_deref().map(String::as_str),
            Some("from_zeroizing")
        );
    }

    /// Nested `message` fields are not considered.
    #[test]
    fn extract_error_message_uses_top_level_only() {
        use super::extract_error_message;

        assert_eq!(
            extract_error_message(r#"{"errors": [{"message": "wrong"}], "message": "right"}"#),
            "right"
        );
    }

    /// Top-level `message` is still found when no other candidate exists.
    #[test]
    fn extract_error_message_finds_simple_top_level() {
        use super::extract_error_message;

        assert_eq!(extract_error_message(r#"{"message": "boom"}"#), "boom");
    }

    /// JSON without a top-level `message` falls back to the raw body.
    #[test]
    fn extract_error_message_no_top_level_returns_body() {
        use super::extract_error_message;

        let body = r#"{"errors": [{"message": "deep"}]}"#;
        assert_eq!(extract_error_message(body), body);
    }

    /// Plain-text bodies are returned unchanged.
    #[test]
    fn extract_error_message_plain_text_passthrough() {
        use super::extract_error_message;

        assert_eq!(extract_error_message("not json at all"), "not json at all");
    }

    /// JSON arrays / scalars at the top level have no `message` field; fall
    /// back to the body.
    #[test]
    fn extract_error_message_top_level_array_returns_body() {
        use super::extract_error_message;

        let body = r#"[{"message": "ignored"}]"#;
        assert_eq!(extract_error_message(body), body);
    }

    /// Long bodies are cut and the original size is noted.
    #[test]
    fn truncate_for_log_caps_long_body() {
        use super::truncate_for_log;

        let body = "x".repeat(10 * 1024 * 1024);
        let logged = truncate_for_log(&body);
        assert!(
            logged.len() <= 300,
            "truncated log line was {} bytes; expected ≤ 300",
            logged.len()
        );
        assert!(
            logged.ends_with(&format!("(truncated, {} bytes)", body.len())),
            "missing/incorrect truncation suffix: {logged}"
        );
    }

    /// Short bodies pass through untouched (no allocation, no suffix).
    #[test]
    fn truncate_for_log_passthrough_short() {
        use super::truncate_for_log;

        let body = r#"{"message":"boom"}"#;
        let logged = truncate_for_log(body);
        assert_eq!(&*logged, body);
        assert!(matches!(logged, std::borrow::Cow::Borrowed(_)));
    }

    /// Truncation must not split a UTF-8 character.
    #[test]
    fn truncate_for_log_respects_utf8_boundary() {
        use super::truncate_for_log;

        // 4-byte char repeated past the cap; cut MUST land on a boundary.
        let body = "💥".repeat(100);
        let logged = truncate_for_log(&body);
        assert!(logged.len() <= 300);
        assert!(logged.contains("(truncated"));
    }
}
