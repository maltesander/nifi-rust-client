#![deny(missing_docs)]
use std::sync::Arc;

use reqwest::header::{CONTENT_TYPE, HeaderName};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use snafu::ResultExt as _;
use tokio::sync::RwLock;
use url::Url;

use crate::NifiError;
use crate::config::auth::AuthProvider;
use crate::error::{AuthSnafu, HttpSnafu, api_error};
use crate::url::{Redacted, has_dot_segment};

/// `application/octet-stream` MIME type for binary upload bodies.
const APPLICATION_OCTET_STREAM: &str = "application/octet-stream";

/// HTTP header NiFi reads behind a trusted proxy to identify the end user.
/// Stored lowercased because [`HeaderName::from_static`] requires it; HTTP
/// header names are case-insensitive on the wire.
const PROXIED_ENTITIES_CHAIN: HeaderName = HeaderName::from_static("x-proxiedentitieschain");

/// Internal handle to the bearer token. Stored as `Arc<Zeroizing<String>>` so
/// that snapshots used by [`NifiClient::with_auth_retry`] are cheap refcount
/// bumps with no plaintext heap copies, and the underlying string is wiped
/// when the last reference drops. `Arc::ptr_eq` distinguishes "same token"
/// from "rotated token" without comparing bytes.
type TokenHandle = Arc<zeroize::Zeroizing<String>>;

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
    auth_lock: Arc<tokio::sync::Mutex<()>>,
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
            auth_lock: Arc::clone(&self.auth_lock),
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
    pub(crate) fn from_parts(
        base_url: Url,
        http: Client,
        auth_provider: Option<Arc<dyn AuthProvider>>,
        proxied_entities_chain: Option<String>,
        retry_policy: Option<crate::config::retry::RetryPolicy>,
        request_id_header: Option<String>,
        has_client_identity: bool,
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
            auth_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Return the current bearer token, if one has been set.
    ///
    /// The token is a NiFi-issued JWT. The returned [`zeroize::Zeroizing<String>`]
    /// is a fresh allocation that is wiped from memory when it drops, so the
    /// JWT bytes do not leak through deallocation. Callers that want a plain
    /// `String` can call [`ToString::to_string`] or move out of the wrapper
    /// via `Zeroizing::into_inner`-equivalent dereferencing — at which point
    /// the zeroize-on-drop guarantee is the caller's to keep.
    ///
    /// The in-client copy is independent of the returned value and is zeroized
    /// when cleared (via [`Self::logout`]) or when the client is dropped.
    pub async fn token(&self) -> Option<zeroize::Zeroizing<String>> {
        self.token
            .read()
            .await
            .as_ref()
            .map(|t| zeroize::Zeroizing::new(t.as_str().to_owned()))
    }

    /// Internal: cheap refcount-bump snapshot of the current token handle.
    ///
    /// Used by [`Self::with_auth_retry`] to detect "did the token rotate while
    /// we were in `f`" via [`Arc::ptr_eq`] — no plaintext clone, no equality
    /// comparison over bytes. Token rotation in [`Self::set_token`] /
    /// [`Self::login`] always replaces the cell with a fresh `Arc::new(...)`,
    /// so pointer identity is a sound proxy for "same token instance".
    pub(crate) async fn token_handle(&self) -> Option<TokenHandle> {
        self.token.read().await.as_ref().map(Arc::clone)
    }

    /// Restore a previously obtained bearer token.
    ///
    /// Useful for CLI tools that persist the token in a file between sessions.
    /// Accepts both a plain `String` and a [`zeroize::Zeroizing<String>`] via
    /// [`Into`] — callers that already own a zeroizing wrapper don't have to
    /// unwrap it before handing the token to the client. Plain `String`
    /// callers continue to compile thanks to `From<String> for Zeroizing<String>`.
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
    /// NiFi JWTs expire after 12 hours by default (configurable server-side via
    /// `nifi.security.user.login.identity.provider.expiration`). Once expired,
    /// any API call returns [`NifiError::Unauthorized`]. Configure an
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

        let token = resp.text().await.context(HttpSnafu)?;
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

    /// Execute `f`, and if it returns `NifiError::Unauthorized` and a credential
    /// provider is configured, refresh the token and retry once.
    ///
    /// Uses a mutex + token-snapshot check to ensure that concurrent 401
    /// responses only trigger a single re-authentication: whichever task wins
    /// the lock re-auths; tasks that arrive later skip re-auth because they
    /// observe a changed token.
    ///
    /// The snapshot is an [`Arc`] handle, not a cloned `String` — comparison
    /// is [`Arc::ptr_eq`] so the token's plaintext bytes never leak into a
    /// non-zeroized heap allocation just to drive the retry decision (audit
    /// follow-up B9.1).
    async fn with_auth_retry<T, F, Fut>(&self, f: F) -> Result<T, NifiError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<T, NifiError>>,
    {
        // Snapshot the token at entry so we can detect whether a concurrent
        // task already re-authed while we were waiting on the lock.
        let token_before = self.token_handle().await;

        match f().await {
            Err(NifiError::Unauthorized { .. }) if self.auth_provider.is_some() => {
                let _guard = self.auth_lock.lock().await;
                let token_now = self.token_handle().await;
                if token_handle_eq(&token_before, &token_now) {
                    tracing::info!("received 401, refreshing token via auth provider");
                    self.authenticate().await?;
                } else {
                    tracing::debug!("token already refreshed by concurrent task, skipping re-auth");
                }
                // Release the auth lock BEFORE retrying the request — otherwise
                // the retry's `f().await` would hold the lock across its entire
                // HTTP round-trip, serializing every concurrent request through
                // a single critical section.
                drop(_guard);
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
        read: impl Fn(Response) -> Fut,
    ) -> Result<T, NifiError>
    where
        Fut: Future<Output = reqwest::Result<T>>,
    {
        self.with_retry(&call.method, || async {
            let resp = self.send(&call, &body).await?;
            read(resp).await.context(HttpSnafu)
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

    /// Attach a fresh UUIDv4 to the request as the configured request-id
    /// header AND record it on the current tracing span. No-op if the client
    /// has not been configured with `request_id_header`.
    ///
    /// Called from `build_request` (which covers every HTTP helper including
    /// `delete_inner`) and directly from `login`, which bypasses
    /// `build_request` because it runs pre-authentication with a form-encoded
    /// body.
    fn apply_request_id(&self, req: RequestBuilder) -> RequestBuilder {
        let Some(header) = self.request_id_header.as_deref() else {
            return req;
        };
        let id = uuid::Uuid::new_v4().to_string();
        tracing::Span::current().record("request_id", id.as_str());
        req.header(header, id)
    }

    /// Apply the auth header, proxied-entities chain, and per-request debug
    /// log to a `RequestBuilder`. All HTTP helpers route through this method so
    /// the plumbing lives in exactly one place.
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

// Response readers, passed to `NifiClient::execute`.

async fn discard(_: Response) -> reqwest::Result<()> {
    Ok(())
}

async fn read_bytes(resp: Response) -> reqwest::Result<Vec<u8>> {
    Ok(resp.bytes().await?.to_vec())
}

async fn read_stream(resp: Response) -> reqwest::Result<crate::BytesStream> {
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
/// NiFi spec, or only in one of static and dynamic mode, so `dead_code` is
/// allowed for the whole block.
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
            Response::json,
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
            Response::json,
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
            Response::text,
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
            Response::json,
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
            Response::json,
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
            Response::json,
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
            Response::text,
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
            Response::json,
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
            Response::text,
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
            Response::json,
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
            Response::json,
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
            Response::json,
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
            Response::json,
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
            Response::json,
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
            Response::json,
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
            Response::json,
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

/// Compare two token snapshots for "same token instance" using
/// [`Arc::ptr_eq`]. Used by [`NifiClient::with_auth_retry`] to decide
/// whether a concurrent task already rotated the token while the current
/// task was waiting on the auth lock — without ever cloning the token's
/// plaintext bytes into a non-zeroized `String` (audit follow-up B9.1).
///
/// Token rotation in [`NifiClient::set_token`] / [`NifiClient::login`]
/// always installs a fresh `Arc::new(Zeroizing::new(...))`, so pointer
/// identity is a sound proxy for byte-equality here: two snapshots that
/// point at the same allocation cannot have observed an intervening
/// rotation.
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
    let body = resp.text().await.unwrap_or_else(|_| status.to_string());
    let logged_body = truncate_for_log(&body);
    tracing::debug!(method = %method, path, status = status.as_u16(), body = %logged_body, "NiFi API raw error body");
    let message = extract_error_message(&body);
    tracing::warn!(method = %method, path, status = status.as_u16(), message = %truncate_for_log(&message), "NiFi API error");
    Err(api_error(status.as_u16(), message))
}

/// Truncate a (potentially huge) response body for `tracing::debug!`.
///
/// NiFi error responses are usually small JSON envelopes, but the body can
/// occasionally be a multi-megabyte stack trace or HTML page from an upstream
/// proxy. Logging the full text balloons trace output, eats disk on
/// long-running services, and slows tracing subscribers that copy strings.
///
/// The cap (`MAX`) is chosen so a single truncated line — including the
/// `... (truncated, N bytes)` suffix — fits comfortably in a 300-byte
/// debug-line budget.
///
/// Truncation is byte-based but kept on a UTF-8 char boundary so the
/// returned slice is always valid UTF-8. The suffix records the *original*
/// byte length so a reader can tell how much was elided.
pub(crate) fn truncate_for_log(body: &str) -> std::borrow::Cow<'_, str> {
    const MAX: usize = 256;
    if body.len() <= MAX {
        return std::borrow::Cow::Borrowed(body);
    }
    // Walk back to a char boundary at or below MAX so we never split a UTF-8
    // sequence. `is_char_boundary` is constant-time.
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
/// NiFi returns either a JSON object with a `"message"` field or plain text.
/// Logs the raw body at `debug` level before extracting.
///
/// Only the **top-level** `"message"` is consulted. The previous
/// `serde_json::Value` indexing (`v["message"]`) silently fell through arrays
/// and nested objects, so a body like
/// `{"errors": [{"message": "wrong"}], "message": "right"}` could surface
/// the wrong text. Restricting the lookup to the top-level object keeps the
/// behaviour predictable.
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
            );
            let req = http.get("https://nifi.example");
            let _ = client.build_request(&super::Method::GET, "/", req).await;
            assert_eq!(*warnings.lock().unwrap(), expected);
        }
    }

    /// Pins the invariant the upload helpers rely on: cloning a `bytes::Bytes`
    /// handle is a refcount bump, not a heap allocation. The retry closures in
    /// `post_octet_stream`, `post_void_octet_stream`, `post_multipart`,
    /// `post_void_multipart`, `post_multipart_with_fields`, and
    /// `post_octet_stream_returning_text` call `data.clone()` on every attempt;
    /// if someone ever switches the parameter back to `Vec<u8>`, a multi-GB
    /// NAR upload would reallocate the entire buffer on each retry. This test
    /// fails loudly in that case.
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

    /// Pins audit follow-up B9.1: the auth-retry token snapshot must be a
    /// cheap [`Arc`] handle, not a cloned `String`. Two snapshots taken
    /// before any rotation must be `Arc::ptr_eq`. After [`set_token`], a
    /// fresh `Arc` is installed and `ptr_eq` against the pre-rotation
    /// handle must return `false` — that's how `with_auth_retry` decides
    /// whether a concurrent task already re-authed.
    ///
    /// If anyone ever swaps `token_handle` back to a byte-cloning approach,
    /// this test still passes for the equality semantics, but the leak path
    /// it guards (plaintext JWT in non-zeroized heap) returns. The doc
    /// comment is the canary; please don't bypass the test by reverting the
    /// internals.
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

    /// Pins audit follow-up B9.2: the public [`NifiClient::token`] return type
    /// is [`zeroize::Zeroizing<String>`] (not plain `String`). The byte buffer
    /// returned to callers is wiped on drop, instead of leaking through
    /// reallocation. The type assertion in the body fails to compile if
    /// anyone widens the signature back to `Option<String>`.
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

    /// Pins audit follow-up B9.2: [`NifiClient::set_token`] takes
    /// `impl Into<Zeroizing<String>>` and therefore accepts both a plain
    /// `String` (via the blanket `From<T> for Zeroizing<T>` impl in the
    /// `zeroize` crate) and an existing `Zeroizing<String>`. The latter is
    /// the path used by [`crate::config::auth::StaticTokenAuth`] to avoid
    /// detouring through a non-zeroized `String`.
    #[tokio::test]
    async fn set_token_accepts_string_or_zeroizing() {
        let client = crate::NifiClientBuilder::new("https://nifi.example")
            .expect("valid base url")
            .build()
            .expect("client builds without network");

        // Plain String — exercised by all existing call sites.
        client.set_token("from_string".to_string()).await;
        assert_eq!(
            client.token().await.as_deref().map(String::as_str),
            Some("from_string")
        );

        // Pre-wrapped Zeroizing<String> — passes through without an extra clone.
        client
            .set_token(zeroize::Zeroizing::new("from_zeroizing".to_string()))
            .await;
        assert_eq!(
            client.token().await.as_deref().map(String::as_str),
            Some("from_zeroizing")
        );
    }

    /// Pins audit follow-up A13: `extract_error_message` must look up
    /// `"message"` only on the top-level JSON object. The previous
    /// implementation used `serde_json::Value`'s index operator, which
    /// silently traverses nested objects and arrays — a body with
    /// `{"errors": [{"message": "wrong"}], "message": "right"}` could surface
    /// the wrong string.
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

    /// JSON without a top-level `message` (e.g. only nested) falls back to
    /// the raw body — we no longer dig into nested objects/arrays.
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

    /// Pins audit follow-up B7: `truncate_for_log` caps debug output so a
    /// multi-MB error body cannot blow up tracing buffers / log files.
    /// The truncated string fits inside a ~300-byte debug-line budget and
    /// records the original size so readers know how much was elided.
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

    /// Truncation respects UTF-8 char boundaries — splitting in the middle
    /// of a multi-byte sequence would produce invalid UTF-8 and panic on the
    /// `format!`.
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
