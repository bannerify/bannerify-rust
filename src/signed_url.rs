//! URLs that render without a request from your server, signed with the API key.

use std::collections::BTreeMap;

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::{Client, ImageFormat, Modification};

/// The optional values of [`Client::generate_image_signed_url`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImageSignedUrlOptions {
    /// The values to change in the template.
    pub modifications: Vec<Modification>,
    /// PNG when not set.
    pub format: Option<ImageFormat>,
    /// The encoder quality of JPEG and WebP, from 1 to 100.
    pub quality: Option<i64>,
    /// For a video template: the frame of the video to draw, from 0.
    pub frame: Option<i64>,
    /// Render the image again at every request.
    pub no_cache: bool,
}

/// What the URL of a video answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoUrlFormat {
    /// The video link: an HLS playlist that starts to play while the video renders.
    M3u8,
    /// A redirect to the MP4 once it rendered, for videos of up to 15 seconds.
    Mp4,
}

/// The optional values of [`Client::generate_video_signed_url`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VideoSignedUrlOptions {
    /// The values to change in the template.
    pub modifications: Vec<Modification>,
    /// The video link ([`VideoUrlFormat::M3u8`]) when not set.
    pub format: Option<VideoUrlFormat>,
    /// Render the video again, even when the same one rendered before.
    pub no_cache: bool,
}

impl Client {
    /// The URL of an image that renders when it is opened. No request is made.
    ///
    /// `GET /v1/templates/signedurl`
    pub fn generate_image_signed_url(
        &self,
        template_id: &str,
        options: &ImageSignedUrlOptions,
    ) -> String {
        let mut params = BTreeMap::new();
        if let Some(format) = &options.format {
            params.insert("format", format.as_str().to_owned());
        }
        if let Some(quality) = options.quality {
            params.insert("quality", quality.to_string());
        }
        if let Some(frame) = options.frame {
            params.insert("frame", frame.to_string());
        }
        if options.no_cache {
            params.insert("nocache", "true".to_owned());
        }
        self.signed_url(template_id, &options.modifications, params)
    }

    /// The URL of a video template, which plays without a request from your server. Video links
    /// are for the Scale and Enterprise plans. No request is made here.
    ///
    /// `GET /v1/templates/signedurl`
    pub fn generate_video_signed_url(
        &self,
        template_id: &str,
        options: &VideoSignedUrlOptions,
    ) -> String {
        let mut params = BTreeMap::new();
        if let Some(format) = options.format {
            let format = match format {
                VideoUrlFormat::M3u8 => "m3u8",
                VideoUrlFormat::Mp4 => "mp4",
            };
            params.insert("format", format.to_owned());
        }
        if options.no_cache {
            params.insert("nocache", "true".to_owned());
        }
        self.signed_url(template_id, &options.modifications, params)
    }

    fn signed_url(
        &self,
        template_id: &str,
        modifications: &[Modification],
        mut params: BTreeMap<&str, String>,
    ) -> String {
        if !modifications.is_empty() {
            let json =
                serde_json::to_string(modifications).expect("a modification always becomes JSON");
            params.insert("modifications", json);
        }
        params.insert("apiKeyHashed", hex(&Sha256::digest(&self.api_key)));
        params.insert("templateId", template_id.to_owned());

        // The server signs the parameters sorted by name and encoded as URLSearchParams does,
        // which is what `form_urlencoded` does.
        let query = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&params)
            .finish();
        let mut mac = Hmac::<Sha256>::new_from_slice(self.api_key.as_bytes())
            .expect("HMAC takes a key of any length");
        mac.update(query.as_bytes());
        let signature = hex(&mac.finalize().into_bytes());

        format!(
            "{}/templates/signedurl?{query}&sign={signature}",
            self.base_url
        )
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
