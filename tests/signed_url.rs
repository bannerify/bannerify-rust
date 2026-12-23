//! The vectors come from the JavaScript `URLSearchParams`, which the server uses to verify a
//! signed URL.

use bannerify::{
    Client, ImageSignedUrlOptions, Modification, VideoSignedUrlOptions, VideoUrlFormat,
};
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../testdata/signed-url-vectors.json"))
        .expect("the vectors are JSON")
}

fn client(vectors: &Value) -> Client {
    Client::builder(vectors["apiKey"].as_str().unwrap())
        .base_url(vectors["baseUrl"].as_str().unwrap())
        .build()
}

fn modifications(golden: &Value) -> Vec<Modification> {
    serde_json::from_value::<Option<Vec<Modification>>>(golden["modifications"].clone())
        .unwrap()
        .unwrap_or_default()
}

#[test]
fn values_are_encoded_like_url_search_params() {
    let vectors = vectors();
    let client = client(&vectors);

    for vector in vectors["encoded"].as_array().unwrap() {
        let input = vector["input"].as_str().unwrap();
        let url = client.generate_image_signed_url(input, &Default::default());
        let want = format!("&templateId={}&sign=", vector["encoded"].as_str().unwrap());
        assert!(url.contains(&want), "{input:?}: {url}");
    }
}

#[test]
fn image_urls_match_the_golden_urls() {
    let vectors = vectors();
    let client = client(&vectors);

    for golden in vectors["golden"].as_array().unwrap() {
        let options = ImageSignedUrlOptions {
            format: serde_json::from_value(golden["format"].clone()).unwrap(),
            modifications: modifications(golden),
            quality: serde_json::from_value(golden["quality"].clone()).unwrap(),
            frame: serde_json::from_value(golden["frame"].clone()).unwrap(),
            no_cache: golden["nocache"].as_bool().unwrap(),
        };
        let url =
            client.generate_image_signed_url(golden["templateId"].as_str().unwrap(), &options);
        assert_eq!(url, golden["url"].as_str().unwrap(), "{}", golden["name"]);
    }
}

#[test]
fn video_urls_match_the_golden_urls() {
    let vectors = vectors();
    let client = client(&vectors);

    for golden in vectors["videoGolden"].as_array().unwrap() {
        let format = golden["format"].as_str().map(|format| match format {
            "mp4" => VideoUrlFormat::Mp4,
            "m3u8" => VideoUrlFormat::M3u8,
            other => panic!("unknown format {other}"),
        });
        let options = VideoSignedUrlOptions {
            format,
            no_cache: golden["nocache"].as_bool().unwrap(),
            modifications: modifications(golden),
        };
        let url =
            client.generate_video_signed_url(golden["templateId"].as_str().unwrap(), &options);
        assert_eq!(url, golden["url"].as_str().unwrap(), "{}", golden["name"]);
    }
}
