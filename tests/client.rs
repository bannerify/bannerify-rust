//! Errors, settings and what is read from answers.

mod common;

use std::time::Duration;

use bannerify::{
    Client, Column, CreateImageOptions, ImageFormat, Modification, TableColumn, VideoStatus,
};
use serde_json::{Value, json};
use wiremock::matchers::{any, header, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn server(response: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(response)
        .mount(&server)
        .await;
    server
}

fn api_error() -> Value {
    json!({ "error": {
        "code": "BAD_REQUEST",
        "message": "Invalid api key",
        "docs": "https://bannerify.co/docs/api-reference/errors/code/BAD_REQUEST",
        "requestId": "req:abc123",
    }})
}

#[tokio::test]
async fn an_error_of_the_api_keeps_its_fields() {
    let server = server(ResponseTemplate::new(400).set_body_json(api_error())).await;
    let client = common::client(&server.uri());

    let errors = [
        client
            .create_image("tpl_x", &Default::default())
            .await
            .unwrap_err(),
        client.get_info().await.unwrap_err(),
    ];

    for error in errors {
        assert_eq!(error.code, "BAD_REQUEST");
        assert_eq!(error.message, "Invalid api key");
        assert_eq!(
            error.docs,
            "https://bannerify.co/docs/api-reference/errors/code/BAD_REQUEST"
        );
        assert_eq!(error.request_id.as_deref(), Some("req:abc123"));
        assert_eq!(
            error.to_string(),
            "BAD_REQUEST: Invalid api key (request req:abc123)"
        );
    }
}

#[tokio::test]
async fn an_answer_without_an_error_object_is_an_http_error() {
    let server = server(ResponseTemplate::new(502).set_body_string("Bad Gateway")).await;

    let error = common::client(&server.uri()).get_info().await.unwrap_err();

    assert_eq!(error.code, "HTTP_ERROR");
    assert_eq!(error.message, "HTTP 502: Bad Gateway");
    assert_eq!(error.request_id, None);
}

#[tokio::test]
async fn a_failed_connection_does_not_show_the_api_key() {
    // Nothing listens on port 1.
    let client = common::client("http://127.0.0.1:1");

    let error = client.get_info().await.unwrap_err();

    assert_eq!(error.code, "HTTP_ERROR");
    assert!(!format!("{error:?} {error}").contains(common::API_KEY));
    assert!(!format!("{client:?}").contains(common::API_KEY));
}

#[tokio::test]
async fn a_wrong_base_url_is_a_request_error() {
    let error = Client::builder("key")
        .base_url("not a url")
        .build()
        .get_info()
        .await
        .unwrap_err();

    assert_eq!(error.code, "REQUEST_ERROR");
}

#[tokio::test]
async fn an_answer_that_cannot_be_read_is_a_json_error() {
    let server = server(ResponseTemplate::new(200).set_body_string("<html>")).await;

    let error = common::client(&server.uri()).get_info().await.unwrap_err();

    assert_eq!(error.code, "JSON_ERROR");
}

#[tokio::test]
async fn a_request_ends_after_the_timeout() {
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(5));
    let server = server(slow).await;
    let client = common::builder(&server.uri())
        .timeout(Duration::from_millis(50))
        .build();

    let error = client.get_info().await.unwrap_err();

    assert_eq!(error.code, "HTTP_ERROR");
    assert!(error.message.contains("timed out"), "{}", error.message);
}

#[tokio::test]
async fn a_request_has_the_key_and_the_name_of_the_sdk() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/info"))
        .and(header("authorization", "Bearer test_key"))
        .and(header(
            "user-agent",
            concat!("bannerify-rust/", env!("CARGO_PKG_VERSION")),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "id": "w", "name": "W", "createdAt": "now" })),
        )
        .expect(1)
        .mount(&server)
        .await;

    // A slash at the end of the base URL does not double.
    common::client(&format!("{}/v1/", server.uri()))
        .get_info()
        .await
        .unwrap();
}

#[tokio::test]
async fn new_fields_and_unknown_values_do_not_break_an_answer() {
    let video = json!({ "id": "vid_1", "status": "paused", "added": { "later": true } });
    let server = server(ResponseTemplate::new(200).set_body_json(video)).await;

    let video = common::client(&server.uri())
        .get_video("vid_1")
        .await
        .unwrap();

    assert_eq!(video.status, VideoStatus::Other("paused".into()));
    assert_eq!(video.url, None);
}

#[tokio::test]
async fn a_path_argument_stays_one_segment() {
    let server = server(ResponseTemplate::new(404).set_body_json(api_error())).await;

    let _ = common::client(&server.uri())
        .get_template("a/b c+d?e")
        .await;

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].url.path(), "/templates/a%2Fb%20c%2Bd%3Fe");
}

#[tokio::test]
async fn only_what_is_set_is_sent() {
    let server = server(ResponseTemplate::new(200).set_body_string("image")).await;
    let client = common::client(&server.uri());

    client
        .create_image("tpl_x", &Default::default())
        .await
        .unwrap();
    let options = CreateImageOptions {
        format: Some(ImageFormat::Webp),
        modifications: vec![Modification {
            visible: Some(false),
            columns: Some(vec![
                "item".into(),
                TableColumn::new("total", "Total").into(),
            ]),
            ..Modification::new("table")
        }],
        ..Default::default()
    };
    let bytes = client.create_image("tpl_x", &options).await.unwrap();

    assert_eq!(bytes, b"image");
    assert!(matches!(
        options.modifications[0].columns.as_deref(),
        Some([Column::Name(_), Column::Object(_)])
    ));
    let requests = server.received_requests().await.unwrap();
    let bodies: Vec<Value> = requests
        .iter()
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect();
    assert_eq!(
        bodies,
        [
            json!({ "apiKey": "test_key", "templateId": "tpl_x" }),
            json!({ "apiKey": "test_key", "templateId": "tpl_x", "format": "webp", "modifications": [
                { "name": "table", "visible": false, "columns": ["item", { "key": "total", "header": "Total" }] },
            ]}),
        ]
    );
}

#[test]
fn a_call_can_move_between_threads() {
    fn send<T: Send>(_: T) {}
    let client = Client::new("key");
    send(client.get_info());
    send(client.create_video("tpl_x", &[]));
    send(client.render_and_wait_video("tpl_x", &[]));
    send(client.render_video("tpl_x", &[]));
}
