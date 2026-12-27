//! The stream of a video render, and its reconnects.

mod common;

use std::time::Duration;

use bannerify::{Error, VideoEvent, VideoEvents, VideoStatus};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DONE: &str = r#"{"type":"done","url":"https://images.bannerify.co/files/a.mp4"}"#;
const CREATED: &str = r#"{"type":"created","id":"vid_1"}"#;

fn done() -> VideoEvent {
    VideoEvent::Done {
        url: "https://images.bannerify.co/files/a.mp4".into(),
    }
}

fn created() -> VideoEvent {
    VideoEvent::Created {
        id: "vid_1".into(),
        warnings: Vec::new(),
    }
}

fn sse(events: &[&str]) -> ResponseTemplate {
    let body: String = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}

async fn collect(mut events: VideoEvents) -> Vec<Result<VideoEvent, Error>> {
    let mut all = Vec::new();
    while let Some(event) = events.next().await {
        all.push(event);
    }
    // Reading past the end is allowed.
    assert!(events.next().await.is_none());
    all
}

async fn mount_render(server: &MockServer, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path("/templates/renderVideo"))
        .and(query_param("stream", "true"))
        .respond_with(response)
        .expect(1)
        .mount(server)
        .await;
}

fn read_video() -> wiremock::MockBuilder {
    Mock::given(method("GET"))
        .and(path("/videos/vid_1"))
        .and(query_param("stream", "true"))
        .and(query_param("apiKey", common::API_KEY))
}

#[tokio::test]
async fn the_events_of_a_render_come_in_order() {
    let server = MockServer::start().await;
    mount_render(
        &server,
        sse(&[
            r#"{"type":"queued","ahead":1}"#,
            r#"{"type":"progress","frame":30,"totalFrames":60,"progress":0.5,"added":1}"#,
            r#"{"type":"added_later"}"#,
            DONE,
            r#"{"type":"queued"}"#,
        ]),
    )
    .await;

    let events = collect(common::client(&server.uri()).render_video("tpl_x", &[])).await;

    assert_eq!(
        events,
        [
            Ok(VideoEvent::Queued { ahead: 1 }),
            Ok(VideoEvent::Progress {
                frame: 30,
                total_frames: 60,
                progress: 0.5
            }),
            Ok(VideoEvent::Unknown),
            Ok(done()),
        ]
    );
    let requests = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body, json!({ "apiKey": "test_key", "templateId": "tpl_x" }));
}

#[tokio::test]
async fn an_error_event_is_the_last_item() {
    let server = MockServer::start().await;
    mount_render(
        &server,
        sse(&[
            r#"{"type":"error","error":{"code":"INTERNAL_SERVER_ERROR","message":"Could not download a clip.","requestId":"req_2"}}"#,
            DONE,
        ]),
    )
    .await;

    let error = common::client(&server.uri())
        .render_and_wait_video("tpl_x", &[])
        .await
        .unwrap_err();

    assert_eq!(error.code, "INTERNAL_SERVER_ERROR");
    assert_eq!(error.message, "Could not download a clip.");
    assert_eq!(error.request_id.as_deref(), Some("req_2"));
}

#[tokio::test]
async fn a_refused_render_is_not_tried_again() {
    let server = MockServer::start().await;
    mount_render(&server, ResponseTemplate::new(500).set_body_string("down")).await;

    let events = collect(common::client(&server.uri()).render_video("tpl_x", &[])).await;

    let [Err(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.message, "HTTP 500: down");
}

#[tokio::test]
async fn a_dropped_stream_reads_the_video_again_without_a_second_render() {
    let server = MockServer::start().await;
    mount_render(&server, sse(&[CREATED])).await;
    // A server error on a read is tried again.
    read_video()
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    read_video()
        .respond_with(sse(&[DONE]))
        .expect(1)
        .mount(&server)
        .await;

    let url = common::client(&server.uri())
        .render_and_wait_video("tpl_x", &[])
        .await
        .unwrap();

    assert_eq!(url, "https://images.bannerify.co/files/a.mp4");
}

#[tokio::test]
async fn a_render_without_an_id_is_not_sent_again() {
    let server = MockServer::start().await;
    mount_render(&server, sse(&[r#"{"type":"queued","ahead":0}"#])).await;

    let events = collect(common::client(&server.uri()).render_video("tpl_x", &[])).await;

    let [Ok(_), Err(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.code, "TIMEOUT_ERROR");
    assert_eq!(
        error.message,
        "lost the connection before the video got an ID"
    );
}

#[tokio::test(start_paused = true)]
async fn the_reads_of_a_video_run_out() {
    let server = MockServer::start().await;
    read_video()
        .respond_with(sse(&[]))
        .expect(5)
        .mount(&server)
        .await;
    let start = tokio::time::Instant::now();

    let events = collect(common::client(&server.uri()).watch_video("vid_1")).await;

    let [Err(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.code, "TIMEOUT_ERROR");
    assert_eq!(
        error.message,
        "lost the connection to the video vid_1; read it again with get_video"
    );
    assert!(start.elapsed() >= Duration::from_secs(1 + 2 + 4 + 8));
}

#[tokio::test]
async fn a_video_that_is_not_there_is_an_error_at_once() {
    let server = MockServer::start().await;
    let missing = json!({ "error": { "code": "NOT_FOUND", "message": "No such video" } });
    read_video()
        .respond_with(ResponseTemplate::new(404).set_body_json(missing))
        .expect(1)
        .mount(&server)
        .await;

    let events = collect(common::client(&server.uri()).watch_video("vid_1")).await;

    assert!(matches!(events.as_slice(), [Err(error)] if error.code == "NOT_FOUND"));
}

#[tokio::test]
async fn create_video_sends_one_request_and_does_not_wait() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/templates/renderVideo"))
        .and(query_param("wait", "false"))
        .respond_with(
            ResponseTemplate::new(202).set_body_json(json!({ "id": "vid_1", "status": "queued" })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let video = common::client(&server.uri())
        .create_video("tpl_x", &[])
        .await
        .unwrap();

    assert_eq!(video.id, "vid_1");
    assert_eq!(video.status, VideoStatus::Queued);
}

/// Reads one request, and returns its first line.
async fn read_request(socket: &mut TcpStream) -> String {
    let mut request = Vec::new();
    loop {
        let mut chunk = [0; 1024];
        let read = socket.read(&mut chunk).await.unwrap();
        assert!(read > 0, "the client closed the connection");
        request.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length: usize = head
            .lines()
            .find_map(|line| {
                line.to_lowercase()
                    .strip_prefix("content-length: ")?
                    .parse()
                    .ok()
            })
            .unwrap_or(0);
        if body.len() >= length {
            return head.lines().next().unwrap().to_owned();
        }
    }
}

const STREAM_HEAD: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n";

async fn write_chunk(socket: &mut TcpStream, text: &str) {
    let chunk = format!("{:x}\r\n{text}\r\n", text.len());
    socket.write_all(chunk.as_bytes()).await.unwrap();
}

#[tokio::test]
async fn an_event_comes_before_the_answer_ends() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (seen, wait) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
        // An event can come in pieces, with CRLF line ends.
        write_chunk(&mut socket, "data: {\"type\":\"queued\",").await;
        write_chunk(&mut socket, "\"ahead\":2}\r\n\r\n").await;
        wait.await.unwrap();
        write_chunk(&mut socket, &format!("data: {DONE}\n\n")).await;
        socket.write_all(b"0\r\n\r\n").await.unwrap();
    });
    let mut events = common::client(&url).render_video("tpl_x", &[]);

    let first = tokio::time::timeout(Duration::from_secs(5), events.next()).await;

    assert_eq!(first.unwrap(), Some(Ok(VideoEvent::Queued { ahead: 2 })));
    seen.send(()).unwrap();
    assert_eq!(events.next().await, Some(Ok(done())));
    server.await.unwrap();
}

#[tokio::test]
async fn a_connection_that_breaks_reads_the_video_again() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let render = read_request(&mut socket).await;
        socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
        write_chunk(&mut socket, &format!("data: {CREATED}\n\ndata: {{\"ty")).await;
        // Closed in the middle of the answer.
        drop(socket);

        let (mut socket, _) = listener.accept().await.unwrap();
        let read = read_request(&mut socket).await;
        socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
        write_chunk(&mut socket, &format!("data: {DONE}\n\n")).await;
        socket.write_all(b"0\r\n\r\n").await.unwrap();
        [render, read]
    });

    let events = collect(common::client(&url).render_video("tpl_x", &[])).await;

    assert_eq!(events, [Ok(created()), Ok(done())]);
    assert_eq!(
        server.await.unwrap(),
        [
            "POST /templates/renderVideo?stream=true HTTP/1.1",
            "GET /videos/vid_1?apiKey=test_key&stream=true HTTP/1.1",
        ]
    );
}
