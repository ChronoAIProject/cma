//! Exercise the protocol adapters through the injectable transport without sockets.
use super::{media_edit, topics, Error, TelegramClient, TelegramTransport};
use crate::{
    media::outbound::PreparedFile,
    net::exchange::{HttpReply, TransportError},
};
use cmaeg_core::{
    channel::Secret,
    message::{NativeMediaKind, NativeMediaUpdate},
};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, StatusCode, Url};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Scripted {
    answers: Mutex<VecDeque<HttpReply>>,
    calls: Mutex<Vec<(String, Vec<u8>)>>,
}
impl Scripted {
    fn answer(&self, status: StatusCode, value: Value) {
        self.answers.lock().unwrap().push_back(HttpReply {
            status,
            headers: HeaderMap::new(),
            body: Ok(serde_json::to_vec(&value).unwrap()),
        });
    }
    fn result(&self, value: Value) {
        self.answer(StatusCode::OK, json!({"ok":true,"result":value}));
    }
    fn take(&self) -> (String, Vec<u8>) {
        self.calls.lock().unwrap().remove(0)
    }
}
impl TelegramTransport for Scripted {
    fn post(
        &self,
        url: Url,
        _headers: HeaderMap,
        body: Vec<u8>,
        _timeout: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        self.calls
            .lock()
            .unwrap()
            .push((url.path().rsplit('/').next().unwrap().into(), body));
        let reply = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted response");
        Box::pin(async move { Ok(reply) })
    }
}
fn fixture() -> (TelegramClient, Arc<Scripted>, Secret) {
    let transport = Arc::new(Scripted::default());
    let client = TelegramClient::new("https://telegram.example", Duration::from_secs(1))
        .unwrap()
        .with_transport(transport.clone());
    (client, transport, Secret::new("77:fixture"))
}
fn file(caption: Option<&str>) -> PreparedFile {
    PreparedFile {
        bytes: vec![1, 2, 3, 4],
        filename: "report.bin".into(),
        mime: "application/octet-stream".into(),
        caption: caption.map(str::to_owned),
    }
}

#[tokio::test]
async fn text_and_topic_adapters_preserve_requests_and_confirmation_rules() {
    let (client, transport, token) = fixture();
    let value = json!({"chat":{"id":-42},"message_thread_id":8,"message_id":800});
    let markup = json!({"inline_keyboard":[]});
    transport.result(value.clone());
    assert_eq!(
        client
            .send_message(&token, "-42", Some("7"), "<literal>", Some(&markup))
            .await,
        Ok("800".into())
    );
    let (method, body) = transport.take();
    assert_eq!(method, "sendMessage");
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"chat_id":"-42","message_thread_id":"7","text":"<literal>","reply_markup":markup})
    );
    transport.result(value);
    assert_eq!(
        client
            .send_confirmed_text_part(&token, "-42", Some("7"), "text")
            .await,
        Err(Error::Unconfirmed)
    );
    transport.take();

    transport.result(json!({"message_thread_id":7,"name":"Topic","icon_color":0}));
    let topic = client
        .create_topic(&token, "77", "-42", "Topic")
        .await
        .unwrap();
    assert_eq!((topic.id.as_str(), topic.name.as_str()), ("7", "Topic"));
    let (method, body) = transport.take();
    assert_eq!(method, "createForumTopic");
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"chat_id":"-42","name":"Topic"})
    );
    transport.result(json!(true));
    client
        .manage_topic(
            &token,
            "77",
            "-42",
            &topics::Scope::General,
            topics::Mutation::Rename { name: "Renamed" },
        )
        .await
        .unwrap();
    let (method, body) = transport.take();
    assert_eq!(method, "editGeneralForumTopic");
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"chat_id":"-42","name":"Renamed"})
    );
}

#[tokio::test]
async fn album_adapter_encodes_files_and_confirms_channel_members_without_senders() {
    let (client, transport, token) = fixture();
    transport.result(json!([
        {"message_id":800,"chat":{"id":-42,"type":"channel"},"media_group_id":"album","document":{},"caption":"first"},
        {"message_id":801,"chat":{"id":-42,"type":"channel"},"media_group_id":"album","document":{}}
    ]));
    let upload = client
        .prepare_album(
            "-42",
            None,
            vec![NativeMediaKind::File; 2],
            vec![file(Some("first")), file(None)],
        )
        .await
        .unwrap();
    assert_eq!(
        client.send_album(&token, "77", upload).await,
        Ok("800".into())
    );
    let (method, body) = transport.take();
    assert_eq!(method, "sendMediaGroup");
    let wire = String::from_utf8_lossy(&body);
    let media: Value = serde_json::from_str(
        wire.split("name=\"media\"\r\n\r\n")
            .nth(1)
            .unwrap()
            .split("\r\n--")
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        media,
        json!([
            {"type":"document","media":"attach://attachment_0","caption":"first"},
            {"type":"document","media":"attach://attachment_1"}
        ])
    );
    for index in 0..2 {
        assert!(wire.contains(&format!(
            "name=\"attachment_{index}\"; filename=\"report.bin\""
        )));
    }
    assert_eq!(
        body.windows(4)
            .filter(|bytes| *bytes == [1, 2, 3, 4])
            .count(),
        2
    );
    assert!(!wire.contains("message_thread_id"));
}

#[tokio::test]
async fn caption_edit_adapter_preserves_entities_and_keeps_timeout_uncertain() {
    let (client, transport, token) = fixture();
    let value = json!({"message_id":800,"chat":{"id":-42},"message_thread_id":7,
        "from":{"id":77,"is_bot":true},"caption":"https://example.com",
        "caption_entities":[{"type":"url","offset":0,"length":19}],
        "document":{"file_id":"locator","file_unique_id":"stable","file_size":4}});
    let current =
        media_edit::snapshot(&value, "77", "-42", Some("7"), "800", NativeMediaKind::File).unwrap();
    for caption in [None, Some(String::new())] {
        let patch = NativeMediaUpdate {
            replacement: None,
            caption: caption.clone(),
            text: None,
        };
        let edit = client
            .prepare_media_edit("-42", "800", &current, &patch, None)
            .await
            .unwrap();
        transport.result(value.clone());
        assert_eq!(client.edit_media(&token, edit).await, Ok(value.clone()));
        let (method, body) = transport.take();
        assert_eq!(method, "editMessageCaption");
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body,
            json!({"chat_id":"-42","message_id":"800",
            "caption":caption.as_deref().unwrap_or(&current.caption),
            "caption_entities":if caption.is_some() {json!([])} else {value["caption_entities"].clone()}})
        );
    }
    let patch = NativeMediaUpdate {
        replacement: None,
        caption: Some("new".into()),
        text: None,
    };
    let edit = client
        .prepare_media_edit("-42", "800", &current, &patch, None)
        .await
        .unwrap();
    transport.answer(StatusCode::REQUEST_TIMEOUT, json!({"ok":false}));
    assert_eq!(
        client.edit_media(&token, edit).await,
        Err(Error::Unconfirmed)
    );
    transport.answer(StatusCode::REQUEST_TIMEOUT, json!({"ok":false}));
    assert_eq!(
        client.send_message(&token, "-42", None, "text", None).await,
        Err(Error::Rejected)
    );
}
