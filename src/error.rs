use std::fmt;

use reqwest::StatusCode;
use serde::Deserialize;

const DOCS: &str = "https://bannerify.co/docs";

/// Why a call failed: the error object of the API, or the same made by the SDK.
///
/// The SDK makes these codes itself: `HTTP_ERROR` (a failed connection, or an answer without an
/// error of the API), `REQUEST_ERROR` (a request that cannot be built, such as from a wrong base
/// URL), `JSON_ERROR` (an answer that cannot be read), and for videos `TIMEOUT_ERROR` and
/// `STREAM_ENDED`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Error {
    /// A machine readable code, such as `BAD_REQUEST`.
    pub code: String,
    /// What went wrong.
    pub message: String,
    /// The page of the documentation about the error.
    #[serde(default)]
    pub docs: String,
    /// The id of the request in the API. Send it when you report a problem.
    #[serde(default)]
    pub request_id: Option<String>,
}

impl Error {
    pub(crate) fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            docs: DOCS.to_owned(),
            request_id: None,
        }
    }

    pub(crate) fn json(error: serde_json::Error) -> Self {
        Self::new("JSON_ERROR", error.to_string())
    }

    /// The error of an answer that did not succeed.
    pub(crate) fn from_response(status: StatusCode, body: &[u8]) -> Self {
        #[derive(Deserialize)]
        struct Envelope {
            error: Error,
        }
        match serde_json::from_slice::<Envelope>(body) {
            Ok(envelope) if !envelope.error.code.is_empty() => envelope.error,
            _ => {
                let start: String = String::from_utf8_lossy(body).chars().take(200).collect();
                Self::new("HTTP_ERROR", format!("HTTP {}: {start}", status.as_u16()))
            }
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        let code = if error.is_builder() {
            "REQUEST_ERROR"
        } else {
            "HTTP_ERROR"
        };
        // The URL of a request holds the API key, so it stays out of the message.
        let error = error.without_url();
        let mut message = error.to_string();
        let mut cause = std::error::Error::source(&error);
        while let Some(source) = cause {
            message = format!("{message}: {source}");
            cause = source.source();
        }
        Self::new(code, message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)?;
        match &self.request_id {
            Some(request_id) => write!(formatter, " (request {request_id})"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Error {}
