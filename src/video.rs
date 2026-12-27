//! Video renders, which answer with a stream of events.

use std::pin::Pin;
use std::time::Duration;

use futures_util::stream::{self, Stream, StreamExt};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::{Method, Response, StatusCode};
use serde::{Deserialize, Serialize};

use crate::client::path_segment;
use crate::{Client, Error, Modification, ModificationWarning, VideoStatus};

/// The waits before each new read of a video whose stream dropped.
const RECONNECT_DELAYS: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];

/// One event of a video render.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum VideoEvent {
    /// The video has an id.
    Created {
        /// The id of the video.
        id: String,
        /// What the render does not use of the modifications.
        #[serde(default)]
        warnings: Vec<ModificationWarning>,
    },
    /// The render waits in line.
    Queued {
        /// How many renders wait before it.
        #[serde(default)]
        ahead: u64,
    },
    /// Frames rendered.
    Progress {
        /// The number of frames rendered.
        #[serde(default)]
        frame: u64,
        /// The number of frames of the video.
        #[serde(default, rename = "totalFrames")]
        total_frames: u64,
        /// From 0 to 1.
        #[serde(default)]
        progress: f64,
    },
    /// The video is stored. It is the last event.
    Done {
        /// The URL of the MP4.
        url: String,
    },
    /// An event that this version of the SDK does not know.
    #[serde(other)]
    Unknown,
}

/// The events of a video render. It ends after [`VideoEvent::Done`], or after an error, which is
/// its last item. Drop it to stop following the render.
pub type VideoEvents = Pin<Box<dyn Stream<Item = Result<VideoEvent, Error>> + Send>>;

/// A video that [`Client::create_video`] started.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CreatedVideo {
    /// The id of the video.
    pub id: String,
    /// [`VideoStatus::Queued`].
    pub status: VideoStatus,
    /// What the render does not use of the modifications.
    #[serde(default)]
    pub warnings: Vec<ModificationWarning>,
}

#[derive(Serialize)]
struct RenderBody<'a> {
    #[serde(rename = "apiKey")]
    api_key: &'a str,
    #[serde(rename = "templateId")]
    template_id: &'a str,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    modifications: &'a [Modification],
}

impl Client {
    /// Renders a video template as an MP4 and streams the events of the render. Each second of
    /// the video counts as one generation, and as two at 60 fps.
    ///
    /// When the stream drops, it reads the same video again by its id, so the video does not
    /// render twice: it waits 1, 2, 4 and 8 seconds before each of 4 attempts.
    ///
    /// `POST /v1/templates/renderVideo`
    pub fn render_video(&self, template_id: &str, modifications: &[Modification]) -> VideoEvents {
        let body = RenderBody {
            api_key: &self.api_key,
            template_id,
            modifications,
        };
        let body = serde_json::to_vec(&body).expect("a modification always becomes JSON");
        Follower::events(self, Some(body), None)
    }

    /// Streams the events of a video again, from its latest one, as [`Client::render_video`]
    /// does.
    ///
    /// `GET /v1/videos/{id}`
    pub fn watch_video(&self, id: &str) -> VideoEvents {
        Follower::events(self, None, Some(id.to_owned()))
    }

    /// Renders a video template as an MP4 and returns its URL once it is stored.
    ///
    /// `POST /v1/templates/renderVideo`
    pub async fn render_and_wait_video(
        &self,
        template_id: &str,
        modifications: &[Modification],
    ) -> Result<String, Error> {
        let mut events = self.render_video(template_id, modifications);
        while let Some(event) = events.next().await {
            if let VideoEvent::Done { url } = event? {
                return Ok(url);
            }
        }
        Err(Error::new(
            "STREAM_ENDED",
            "the render ended before the video was done",
        ))
    }

    /// Starts the render of a video template and returns its id at once. The request is never
    /// sent again, because a second request renders a second video. Read the video later with
    /// [`Client::get_video`] or [`Client::watch_video`].
    ///
    /// `POST /v1/templates/renderVideo`
    pub async fn create_video(
        &self,
        template_id: &str,
        modifications: &[Modification],
    ) -> Result<CreatedVideo, Error> {
        let body = RenderBody {
            api_key: &self.api_key,
            template_id,
            modifications,
        };
        let request = self
            .request(Method::POST, "/templates/renderVideo")
            .query(&[("wait", "false")])
            .json(&body);
        self.receive_json(request).await
    }
}

/// What reads the events of one video until "done" or an error.
struct Follower {
    client: Client,
    /// The body of the render while it is not sent. It is never sent again, because that renders
    /// and bills a second video.
    render: Option<Vec<u8>>,
    /// The id of the video, once known.
    id: Option<String>,
    response: Option<Response>,
    /// The bytes of the stream that are not a whole line yet.
    buffer: Vec<u8>,
    /// The `data` lines of the event being read.
    data: Vec<String>,
    attempts: usize,
    ended: bool,
}

impl Follower {
    fn events(client: &Client, render: Option<Vec<u8>>, id: Option<String>) -> VideoEvents {
        let follower = Self {
            client: client.clone(),
            render,
            id,
            response: None,
            buffer: Vec::new(),
            data: Vec::new(),
            attempts: 0,
            ended: false,
        };
        let events = stream::unfold(follower, |mut follower| async move {
            let event = follower.next().await?;
            Some((event, follower))
        });
        Box::pin(events.fuse())
    }

    async fn next(&mut self) -> Option<Result<VideoEvent, Error>> {
        if self.ended {
            return None;
        }
        let event = self.read().await;
        self.ended = matches!(event, Err(_) | Ok(VideoEvent::Done { .. }));
        Some(event)
    }

    /// The next event, over as many connections as it takes.
    async fn read(&mut self) -> Result<VideoEvent, Error> {
        loop {
            if let Some(data) = self.next_data() {
                let event = parse_event(&data)?;
                if let VideoEvent::Created { id, .. } = &event {
                    self.id = Some(id.clone());
                }
                return Ok(event);
            }
            let dropped = match &mut self.response {
                Some(response) => match response.chunk().await {
                    Ok(Some(bytes)) => {
                        self.buffer.extend_from_slice(&bytes);
                        continue;
                    }
                    Ok(None) => None,
                    Err(error) => Some(Error::from(error)),
                },
                None => match self.connect().await? {
                    Connection::Open(response) => {
                        self.response = Some(response);
                        continue;
                    }
                    Connection::Dropped(error) => Some(error),
                },
            };
            self.reconnect(dropped).await?;
        }
    }

    /// The data of the next whole event in the buffer. An event ends with an empty line.
    fn next_data(&mut self) -> Option<String> {
        while let Some(end) = self.buffer.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some(value) = line.strip_prefix("data:") {
                self.data.push(value.trim().to_owned());
            } else if line.is_empty() && !self.data.is_empty() {
                return Some(std::mem::take(&mut self.data).join("\n"));
            }
        }
        None
    }

    /// Sends the render, or else reads the video by its id. A refused request is an error,
    /// except a server error on a read, which counts as a dropped connection.
    async fn connect(&mut self) -> Result<Connection, Error> {
        let render = self.render.take();
        let is_read = render.is_none();
        let request = match render {
            Some(body) => self
                .client
                .request(Method::POST, "/templates/renderVideo")
                .header(CONTENT_TYPE, "application/json")
                .body(body),
            None => {
                let id = self.id.as_deref().unwrap_or_default();
                self.client
                    .request(Method::GET, &format!("/videos/{}", path_segment(id)))
                    .query(&[("apiKey", &self.client.api_key)])
            }
        };
        let request = request
            .query(&[("stream", "true")])
            .header(ACCEPT, "text/event-stream");
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) if error.is_builder() => return Err(error.into()),
            Err(error) => return Ok(Connection::Dropped(error.into())),
        };
        let status = response.status();
        if status == StatusCode::OK {
            return Ok(Connection::Open(response));
        }
        let body = response.bytes().await.unwrap_or_default();
        let error = Error::from_response(status, &body);
        if is_read && status.is_server_error() {
            Ok(Connection::Dropped(error))
        } else {
            Err(error)
        }
    }

    /// Waits before the next read of the video, or fails when there is none left.
    async fn reconnect(&mut self, cause: Option<Error>) -> Result<(), Error> {
        self.response = None;
        self.buffer.clear();
        self.data.clear();
        let delay = RECONNECT_DELAYS.get(self.attempts);
        let (Some(_), Some(delay)) = (&self.id, delay) else {
            let mut message = match &self.id {
                Some(id) => {
                    format!("lost the connection to the video {id}; read it again with get_video")
                }
                None => "lost the connection before the video got an ID".to_owned(),
            };
            if let Some(cause) = cause {
                message = format!("{message} ({})", cause.message);
            }
            return Err(Error::new("TIMEOUT_ERROR", message));
        };
        self.attempts += 1;
        tokio::time::sleep(*delay).await;
        Ok(())
    }
}

enum Connection {
    Open(Response),
    Dropped(Error),
}

fn parse_event(data: &str) -> Result<VideoEvent, Error> {
    #[derive(Deserialize)]
    struct Failure {
        error: Error,
    }
    let value: serde_json::Value = serde_json::from_str(data).map_err(Error::json)?;
    if value["type"] == "error" {
        let failure: Failure = serde_json::from_value(value).map_err(Error::json)?;
        return Err(failure.error);
    }
    serde_json::from_value(value).map_err(Error::json)
}
