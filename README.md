# Bannerify Rust SDK

The official Rust SDK for [Bannerify](https://bannerify.co): images, PDFs and videos from templates.

## Install

```sh
cargo add bannerify
cargo add tokio --features macros,rt-multi-thread
```

The client is async and uses [Tokio](https://tokio.rs) and [reqwest](https://docs.rs/reqwest) with rustls. It needs Rust 1.88 or later.

## Your first image

Create a template in the [dashboard](https://bannerify.co), and an API key on its API Keys page. Keep the key on your server.

```rust,no_run
use bannerify::{Client, CreateImageOptions, Modification};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new(std::env::var("BANNERIFY_API_KEY")?);

    let png = client
        .create_image(
            "tpl_xxxxxxxxx",
            &CreateImageOptions {
                modifications: vec![Modification {
                    text: Some("Hello from Rust".into()),
                    ..Modification::new("title")
                }],
                ..Default::default()
            },
        )
        .await?;

    std::fs::write("image.png", png)?;
    Ok(())
}
```

A `Modification` names a layer and sets the fields that change. Build it with `Modification::new` and the fields you need. `value` sets the main value of a layer, whatever its type.

The answers of `create_stored_image`, `create_stored_pdf` and the video methods have `warnings`: what the render did not use of the modifications.

## PDFs, stored files and templates

`create_image` and `create_pdf` return the bytes of the file. `create_stored_image` and `create_stored_pdf` save it and return its URL.

```rust,no_run
use bannerify::{Client, CreateStoredImageOptions, ImageFormat, ListTemplatesOptions, S3Config};

async fn example(client: &Client) -> Result<(), bannerify::Error> {
    let pdf = client.create_pdf("tpl_xxxxxxxxx", &Default::default()).await?;
    println!("{} bytes", pdf.len());

    let stored = client
        .create_stored_image(
            "tpl_xxxxxxxxx",
            &CreateStoredImageOptions {
                format: Some(ImageFormat::Webp),
                quality: Some(80),
                // Your own S3-compatible bucket, on the Scale and Enterprise plans.
                s3_config: Some(S3Config::new(
                    "s3.amazonaws.com",
                    "us-east-1",
                    "my-bucket",
                    "access-key",
                    "secret-key",
                )),
                ..Default::default()
            },
        )
        .await?;
    println!("{}", stored.url);

    let templates = client
        .list_templates(&ListTemplatesOptions {
            include_layers: Some(true),
            ..Default::default()
        })
        .await?;
    for template in templates {
        println!("{} {}", template.id, template.name);
    }
    Ok(())
}
```

## Tables and charts

```rust,no_run
use bannerify::{Column, Modification, TableColumn, TableColumnAlign};

let table = Modification {
    columns: Some(vec![
        Column::from("item"),
        Column::from(TableColumn {
            align: Some(TableColumnAlign::Right),
            ..TableColumn::new("total", "Total")
        }),
    ]),
    // `rows` takes any JSON: add `serde_json` to use its `json!` macro.
    rows: Some(vec![serde_json::json!({ "item": "Seat", "total": "$9" })]),
    ..Modification::new("items")
};
```

## Errors

Every call that sends a request returns [`Error`], with the `code`, `message`, `docs` and `request_id` of the API. Send the request id when you report a problem.

```rust,no_run
use bannerify::Client;

async fn example(client: &Client) {
    match client.get_info().await {
        Ok(info) => println!("the key works for {}", info.name),
        Err(error) if error.code == "USAGE_EXCEEDED" => println!("the quota is used up"),
        // Prints for example `BAD_REQUEST: Invalid api key (request req:abc123)`.
        Err(error) => println!("{error}, see {}", error.docs),
    }
}
```

The SDK makes some codes itself: `HTTP_ERROR` (a failed connection, or an answer without an error of the API), `REQUEST_ERROR` (a request that cannot be built), `JSON_ERROR` (an answer that cannot be read), and for videos `TIMEOUT_ERROR` and `STREAM_ENDED`.

## Video

A video template renders as an MP4. Each second of the video counts as one generation, and as two at 60 fps.

`render_video` is a [`Stream`](https://docs.rs/futures-util) of events. Add `futures-util` to read it.

```rust,no_run
use bannerify::{Client, VideoEvent};
use futures_util::StreamExt;

async fn example(client: &Client) -> Result<(), bannerify::Error> {
    let mut events = client.render_video("tpl_xxxxxxxxx", &[]);
    while let Some(event) = events.next().await {
        match event? {
            VideoEvent::Created { id, .. } => println!("video {id}"),
            VideoEvent::Queued { ahead } => println!("{ahead} renders wait before it"),
            VideoEvent::Progress { progress, .. } => println!("{:.0}%", progress * 100.0),
            VideoEvent::Done { url } => println!("{url}"),
            _ => {}
        }
    }

    // Or only wait for the URL of the MP4.
    let url = client.render_and_wait_video("tpl_xxxxxxxxx", &[]).await?;
    println!("{url}");
    Ok(())
}
```

The video renders to its end even when the connection drops. The SDK then reads the same video again by its id: it waits 1, 2, 4 and 8 seconds before each of 4 attempts, and it never sends the render again. When the attempts run out, the stream ends with the error `TIMEOUT_ERROR`. The timeout of the client does not apply to the stream, because a video can wait in line for minutes. Drop the stream to stop following the render.

To start a video without waiting:

```rust,no_run
use bannerify::Client;

async fn example(client: &Client) -> Result<(), bannerify::Error> {
    let created = client.create_video("tpl_xxxxxxxxx", &[]).await?;

    // Later: its status and URL, or its events from the latest one.
    let video = client.get_video(&created.id).await?;
    println!("{} {:?}", video.status.as_str(), video.url);
    let events = client.watch_video(&created.id);
    Ok(())
}
```

`create_video` sends the render once and never again, because a second request renders a second video.

## Signed URLs

A signed URL renders when it is opened, without a request from your server. The API key signs it and is not part of it.

```rust,no_run
use bannerify::{Client, ImageSignedUrlOptions, Modification, VideoSignedUrlOptions, VideoUrlFormat};

fn example(client: &Client) {
    let image = client.generate_image_signed_url(
        "tpl_xxxxxxxxx",
        &ImageSignedUrlOptions {
            modifications: vec![Modification {
                text: Some("Hi, Ada".into()),
                ..Modification::new("title")
            }],
            ..Default::default()
        },
    );
    println!(r#"<img src="{image}">"#);

    // The video link: an HLS playlist that starts to play while the video renders. Safari
    // plays HLS in a <video>; other browsers need a player such as hls.js.
    let playlist = client.generate_video_signed_url("tpl_xxxxxxxxx", &Default::default());

    // A redirect to the MP4, for videos of up to 15 seconds.
    let mp4 = client.generate_video_signed_url(
        "tpl_xxxxxxxxx",
        &VideoSignedUrlOptions {
            format: Some(VideoUrlFormat::Mp4),
            ..Default::default()
        },
    );
}
```

Video links are for the Scale and Enterprise plans.

## Settings

```rust,no_run
use std::time::Duration;

use bannerify::Client;

let client = Client::builder("YOUR_API_KEY")
    .timeout(Duration::from_secs(30))
    .base_url("https://api.bannerify.co/v1")
    .build();
```

`http_client` takes your own `reqwest::Client`, for a proxy or other settings.

## Methods

<!-- methods:start -->
| Method | Endpoint | What it does |
| --- | --- | --- |
| `create_image` | `POST /v1/templates/createImage` | Render a template as an image and return the image file in the response body. |
| `create_pdf` | `POST /v1/templates/createPdf` | Render a template as a PDF and return the PDF file in the response body. |
| `create_stored_image` | `POST /v1/templates/createStoredImage` | Render a template as an image, save the file, and return its URL. |
| `create_stored_pdf` | `POST /v1/templates/createStoredPdf` | Render a template as a PDF, save the file, and return its URL. |
| `get_info` | `GET /v1/info` | Return the id, name, and creation date of the workspace that owns the API key. |
| `generate_image_signed_url` | `GET /v1/templates/signedurl` | The URL of an image that renders when it is opened. |
| `generate_video_signed_url` | `GET /v1/templates/signedurl` | The URL of a video that plays without a request from your server. |
| `get_template` | `GET /v1/templates/{id}` | Return one template with its layers: the name, the fields that a modification can change, and the value of each. |
| `get_video` | `GET /v1/videos/{id}` | Read a video of `POST /v1/templates/renderVideo` by its id: its status, and its URL once it is done. |
| `list_templates` | `GET /v1/templates` | List the templates of the workspace that owns the API key. |
| `render_video` | `POST /v1/templates/renderVideo` | Render a video and stream its events. |
| `render_and_wait_video` | `POST /v1/templates/renderVideo` | Render a video and return its URL. |
| `create_video` | `POST /v1/templates/renderVideo` | Start a video and return its id at once. |
| `watch_video` | `GET /v1/videos/{id}` | Stream the events of a video again. |
<!-- methods:end -->

## Development

`src/types_gen.rs`, `src/client_gen.rs`, `tests/requests/dispatch_gen.rs`, `testdata/requests.json` and the table above come from the OpenAPI spec of the API. Do not edit them: in the Bannerify repository, `bun run sdks:generate` writes them.

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## License

MIT
