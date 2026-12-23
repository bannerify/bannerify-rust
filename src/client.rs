use std::fmt;
use std::time::Duration;

use reqwest::{Method, RequestBuilder};
use serde::de::DeserializeOwned;

use crate::Error;

const DEFAULT_BASE_URL: &str = "https://api.bannerify.co/v1";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const USER_AGENT: &str = concat!("bannerify-rust/", env!("CARGO_PKG_VERSION"));

/// The client of the Bannerify API. A clone shares the connections of the original.
///
/// Keep the API key on the server.
#[derive(Clone)]
pub struct Client {
    pub(crate) api_key: String,
    pub(crate) base_url: String,
    http: reqwest::Client,
    timeout: Duration,
}

/// Builds a [`Client`] that differs from the defaults.
#[must_use]
pub struct ClientBuilder {
    api_key: String,
    base_url: String,
    http: Option<reqwest::Client>,
    timeout: Duration,
}

impl ClientBuilder {
    /// The URL of the API, `https://api.bannerify.co/v1` by default.
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// How long one request may take, 60 seconds by default. It does not apply to the stream of
    /// a video render, which can wait in line for minutes.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Your own reqwest client, for a proxy or other settings. A timeout that you set on it also
    /// ends the stream of a video render.
    pub fn http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Some(http);
        self
    }

    /// The client.
    ///
    /// # Panics
    ///
    /// As [`reqwest::Client::new`], when no client of your own is set and the TLS backend cannot
    /// start.
    pub fn build(self) -> Client {
        Client {
            api_key: self.api_key,
            base_url: self.base_url.trim_end_matches('/').to_owned(),
            http: self.http.unwrap_or_default(),
            timeout: self.timeout,
        }
    }
}

impl Client {
    /// A client with the default settings.
    ///
    /// # Panics
    ///
    /// As [`reqwest::Client::new`], when the TLS backend cannot start.
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::builder(api_key).build()
    }

    /// A client with your own settings.
    pub fn builder(api_key: impl Into<String>) -> ClientBuilder {
        ClientBuilder {
            api_key: api_key.into(),
            base_url: DEFAULT_BASE_URL.to_owned(),
            http: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// A request to `path` under the base URL, with the headers of every request.
    pub(crate) fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base_url))
            .bearer_auth(&self.api_key)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
    }

    /// The body of a successful answer.
    pub(crate) async fn receive_bytes(&self, request: RequestBuilder) -> Result<Vec<u8>, Error> {
        let response = request.timeout(self.timeout).send().await?;
        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            return Err(Error::from_response(status, &body));
        }
        Ok(body.into())
    }

    /// The JSON of a successful answer.
    pub(crate) async fn receive_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, Error> {
        let body = self.receive_bytes(request).await?;
        serde_json::from_slice(&body).map_err(Error::json)
    }
}

/// The API key is not shown.
impl fmt::Debug for Client {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Client")
            .field("base_url", &self.base_url)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// A value as one segment of a path.
pub(crate) fn path_segment(value: &str) -> String {
    // A form encodes a space as `+` and a `+` as `%2B`, so every `+` left is a space.
    form_urlencoded::byte_serialize(value.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
