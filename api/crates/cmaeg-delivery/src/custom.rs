use serde_json::{json, Value};

pub struct EventIdentity<'a> {
    pub event_id: &'a str,
    pub conversation_id: &'a str,
}

#[derive(Clone, Copy)]
pub enum EffectKind {
    Delta,
    Message,
    Completed,
    Failed,
}

pub enum Effect<'a> {
    Delta(&'a str),
    Message { text: &'a str, message: Value },
    Completed(Option<&'a str>),
    Failed { problem: Value },
}

pub struct Frame {
    pub name: &'static str,
    pub data: Value,
    pub terminal: bool,
}

impl EffectKind {
    pub fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }

    pub fn webhook_name(self) -> Option<&'static str> {
        match self {
            Self::Delta => None,
            Self::Message => Some("cmaeg.response.message"),
            Self::Completed => Some("cmaeg.response.completed"),
            Self::Failed => Some("cmaeg.response.failed"),
        }
    }
}

pub fn data(
    event: EventIdentity<'_>,
    text: Option<&str>,
    message: Option<Value>,
    error: Option<Value>,
) -> Value {
    json!({"conversation_id":event.conversation_id,"event_id":event.event_id,"text":text,"message":message,"error":error})
}

pub fn frame(event: EventIdentity<'_>, effect: Effect<'_>) -> Frame {
    let (name, data, kind) = match effect {
        Effect::Delta(text) => (
            "cmaeg.text.delta",
            json!({"event_id":event.event_id,"conversation_id":event.conversation_id,"text":text}),
            EffectKind::Delta,
        ),
        Effect::Message { text, message } => (
            "cmaeg.message",
            data(event, Some(text), Some(message), None),
            EffectKind::Message,
        ),
        Effect::Completed(text) => (
            "cmaeg.completed",
            data(event, text, None, None),
            EffectKind::Completed,
        ),
        Effect::Failed { problem } => (
            "cmaeg.failed",
            data(event, None, None, Some(problem)),
            EffectKind::Failed,
        ),
    };
    Frame {
        name,
        data,
        terminal: kind.terminal(),
    }
}

pub fn response_frame(mut frame: Frame, response_id: &str, media_url: &str) -> Frame {
    frame.data["response_id"] = response_id.into();
    frame.data["media_pending"] = true.into();
    frame.data["media_responses_url"] = media_url.into();
    frame.name = match frame.name {
        "cmaeg.completed" => "cmaeg.response.completed",
        "cmaeg.failed" => "cmaeg.response.failed",
        name => name,
    };
    frame.terminal = false;
    frame
}

pub fn media_completion(mut data: Value, failed: bool) -> Frame {
    data["media_complete"] = (!failed).into();
    data["status"] = if failed { "incomplete" } else { "completed" }.into();
    Frame {
        name: if failed {
            "cmaeg.failed"
        } else {
            "cmaeg.completed"
        },
        data,
        terminal: true,
    }
}

pub fn media_responses_path(channel_id: &str, event_id: &str) -> String {
    let mut url = url::Url::parse("https://gateway.invalid/").expect("static origin");
    url.path_segments_mut()
        .expect("static URL supports path")
        .extend([
            "v1",
            "channels",
            channel_id,
            "events",
            event_id,
            "media-responses",
        ]);
    url.path().into()
}
