//! Native uploads use bounded prepared bytes, never platform file locators or remote URLs.
#[path = "media_album.rs"]
mod album;
#[path = "media_native_presentation.rs"]
mod native_presentation;
use super::{positive, valid_token, Error, TelegramClient};
use crate::media::outbound::{PreparedFile, MAX_OUTBOUND_BYTES};
pub(crate) use album::{album_supported, AlbumUpload};
use cmaeg_core::{channel::Secret, message::NativeMediaKind};
use http_body_util::BodyExt;
use reqwest::{
    header::HeaderMap,
    multipart::{Form, Part},
};
use serde_json::Value;

/// Fully encoded before the first platform write; no credentials or editable reference.
pub(crate) struct MediaUpload {
    method: &'static str,
    chat: String,
    thread: Option<String>,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl TelegramClient {
    pub(crate) async fn prepare_media(
        &self,
        chat: &str,
        thread: Option<&str>,
        kind: NativeMediaKind,
        file: PreparedFile,
    ) -> Result<MediaUpload, Error> {
        self.prepare_media_with_markup(chat, thread, kind, file, None)
            .await
    }

    pub(crate) async fn prepare_media_with_markup(
        &self,
        chat: &str,
        thread: Option<&str>,
        kind: NativeMediaKind,
        mut file: PreparedFile,
        markup: Option<&Value>,
    ) -> Result<MediaUpload, Error> {
        if !chat
            .parse::<i64>()
            .is_ok_and(|id| id != 0 && id.to_string() == chat)
            || thread.is_some_and(|id| {
                !id.parse::<i64>()
                    .is_ok_and(|n| n > 0 && n.to_string() == id)
            })
            || file.bytes.is_empty()
            || file.bytes.len() as u64 > MAX_OUTBOUND_BYTES
        {
            return Err(Error::Rejected);
        }
        if crate::media::presentations::special(kind)
            && (markup.is_some() || !native_presentation::prepare(kind, &mut file))
        {
            return Err(Error::Rejected);
        }
        let protocol_kind = super::protocol::media_kind(kind);
        let (method, field) = (protocol_kind.send_method(), protocol_kind.field());
        let part = Part::bytes(file.bytes)
            .file_name(file.filename)
            .mime_str(&file.mime)
            .map_err(|_| Error::Rejected)?;
        let mut form = Form::new()
            .text("chat_id", chat.to_owned())
            .part(field, part);
        if let Some(thread) = thread {
            form = form.text("message_thread_id", thread.to_owned());
        }
        if let Some(caption) = file.caption {
            form = form.text("caption", caption);
        }
        if let Some(markup) = markup {
            form = form.text(
                "reply_markup",
                serde_json::to_string(markup).map_err(|_| Error::Rejected)?,
            );
        }
        // The reqwest encoder escapes multipart metadata; collection is safe because
        // every part is an already bounded in-memory byte vector or validated string.
        let mut request = self
            .http
            .post(self.origin.clone())
            .multipart(form)
            .build()
            .map_err(|_| Error::Rejected)?;
        let body = request
            .body_mut()
            .take()
            .ok_or(Error::Rejected)?
            .collect()
            .await
            .map_err(|_| Error::Rejected)?
            .to_bytes()
            .to_vec();
        if body.len() as u64 > MAX_OUTBOUND_BYTES + 16 * 1024 {
            return Err(Error::Rejected);
        }
        Ok(MediaUpload {
            method,
            chat: chat.to_owned(),
            thread: thread.map(str::to_owned),
            headers: request.headers().clone(),
            body,
        })
    }

    /// Every native upload is a single attempt. An unconfirmed write is never retried.
    pub(crate) async fn send_media_result(
        &self,
        token: &Secret,
        bot: &str,
        upload: MediaUpload,
    ) -> Result<Value, Error> {
        let chat = upload.chat.clone();
        let thread = upload.thread.clone();
        let expected = match upload.method {
            "sendVoice" => Some("voice"),
            "sendAnimation" => Some("animation"),
            "sendSticker" => Some("sticker"),
            _ => None,
        };
        let value = self.send_upload(token, bot, upload).await?;
        message_identity(&value, &chat, thread.as_deref())?;
        if expected.is_some_and(|kind| !value[kind].is_object()) {
            return Err(Error::Unconfirmed);
        }
        Ok(value)
    }

    async fn send_upload(
        &self,
        token: &Secret,
        bot: &str,
        upload: MediaUpload,
    ) -> Result<Value, Error> {
        if !media_token_matches(token, bot) {
            return Err(Error::Rejected);
        }
        let endpoint = self
            .origin
            .join(&format!("/bot{}/{}", token.as_str(), upload.method))
            .map_err(|_| Error::Rejected)?;
        let reply = self
            .transport
            .post(endpoint, upload.headers, upload.body, self.timeout)
            .await
            .map_err(|_| Error::Unconfirmed)?;
        let bytes = reply.body.map_err(|_| Error::Unconfirmed)?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Unconfirmed)?;
        cmaeg_telegram::classify_response(
            reply.status.as_u16(),
            value,
            cmaeg_telegram::ResponseKind::Call,
        )
    }

    pub(crate) async fn send_media(
        &self,
        token: &Secret,
        bot: &str,
        upload: MediaUpload,
    ) -> Result<String, Error> {
        let value = self.send_media_result(token, bot, upload).await?;
        positive(&value["message_id"])
    }

    /// Text in a media batch uses the same sealed topic and stricter receipt check.
    /// The retained ordinary text/effect path is independent of this new path.
    pub(crate) async fn send_media_text(
        &self,
        token: &Secret,
        bot: &str,
        chat: &str,
        thread: Option<&str>,
        text: &str,
    ) -> Result<String, Error> {
        if !media_token_matches(token, bot) {
            return Err(Error::Rejected);
        }
        let body = cmaeg_telegram::message::text_body(chat, thread, text, None);
        let value = self.call(token, "sendMessage", &body).await?;
        message_identity(&value, chat, thread)
    }
}

pub(crate) fn media_token_matches(token: &Secret, bot: &str) -> bool {
    valid_token(token.as_str())
        && token
            .as_str()
            .split_once(':')
            .is_some_and(|(id, _)| id == bot)
}
pub(super) use cmaeg_telegram::message::message_identity;
