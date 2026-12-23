//! Helpers of the tests.

use bannerify::{Client, ClientBuilder};

pub const API_KEY: &str = "test_key";

/// A client of a local server. A proxy of the environment would not reach it.
pub fn builder(base_url: &str) -> ClientBuilder {
    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("a reqwest client");
    Client::builder(API_KEY)
        .base_url(base_url)
        .http_client(http)
}

pub fn client(base_url: &str) -> Client {
    builder(base_url).build()
}
