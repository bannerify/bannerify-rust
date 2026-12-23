#![doc = include_str!("../README.md")]

mod client;
mod client_gen;
mod error;
mod signed_url;
mod types_gen;
mod video;

pub use client::{Client, ClientBuilder};
pub use error::Error;
pub use signed_url::{ImageSignedUrlOptions, VideoSignedUrlOptions, VideoUrlFormat};
pub use types_gen::*;
pub use video::{CreatedVideo, VideoEvent, VideoEvents};
