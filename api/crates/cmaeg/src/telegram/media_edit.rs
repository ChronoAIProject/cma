//! Ordinary single-media edits: exact message IDs, one request, verified Message response.
use super::{Error, TelegramClient};
use crate::{
    media::outbound::PreparedFile,
    native_media::model::{FileFact, Observation, Snapshot},
};
use cmaeg_core::{
    channel::Secret,
    message::{NativeMediaKind, NativeMediaUpdate},
};
use http_body_util::BodyExt;
use reqwest::{
    header::{HeaderMap, HeaderValue, CONTENT_TYPE},
    multipart::{Form, Part},
};
use serde_json::{json, Value};

pub(crate) struct PreparedEdit {
    method: &'static str,
    headers: HeaderMap,
    pub(super) body: Vec<u8>,
}
impl TelegramClient {
    pub(crate) async fn prepare_media_edit(
        &self,
        chat: &str,
        message: &str,
        current: &Snapshot,
        patch: &NativeMediaUpdate,
        file: Option<PreparedFile>,
    ) -> Result<PreparedEdit, Error> {
        let kind = current.kind;
        let caption = patch.caption.as_deref().unwrap_or(&current.caption);
        let replace_caption = patch.caption.is_some();
        if caption.encode_utf16().count() > 1024 {
            return Err(Error::Rejected);
        }
        let Some(file) = file else {
            let mut payload = json!({"chat_id":chat,"message_id":message,"caption":caption});
            super::media_presentation::apply(
                &mut payload,
                current.presentation.as_ref(),
                replace_caption,
                false,
                kind,
            )?;
            return Ok(PreparedEdit {
                method: "editMessageCaption",
                headers: HeaderMap::from_iter([(
                    CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                )]),
                body: serde_json::to_vec(&payload).map_err(|_| Error::Rejected)?,
            });
        };
        let field = family(kind).ok_or(Error::Rejected)?;
        let mut media = json!({"type":field,"media":"attach://replacement","caption":caption});
        super::media_presentation::apply(
            &mut media,
            current.presentation.as_ref(),
            replace_caption,
            true,
            kind,
        )?;
        let part = Part::bytes(file.bytes)
            .file_name(file.filename)
            .mime_str(&file.mime)
            .map_err(|_| Error::Rejected)?;
        let form = Form::new()
            .text("chat_id", chat.to_owned())
            .text("message_id", message.to_owned())
            .text("media", media.to_string())
            .part("replacement", part);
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
        if body.len() > crate::media::outbound::MAX_OUTBOUND_BYTES as usize + 16384 {
            return Err(Error::Rejected);
        }
        Ok(PreparedEdit {
            method: "editMessageMedia",
            headers: request.headers().clone(),
            body,
        })
    }
    pub(crate) async fn edit_media(
        &self,
        token: &Secret,
        edit: PreparedEdit,
    ) -> Result<Value, Error> {
        let endpoint = self
            .origin
            .join(&format!("/bot{}/{}", token.as_str(), edit.method))
            .map_err(|_| Error::Rejected)?;
        let reply = self
            .transport
            .post(endpoint, edit.headers, edit.body, self.timeout)
            .await
            .map_err(|_| Error::Unconfirmed)?;
        let bytes = reply.body.map_err(|_| Error::Unconfirmed)?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Unconfirmed)?;
        cmaeg_telegram::classify_response(
            reply.status.as_u16(),
            value,
            cmaeg_telegram::ResponseKind::MediaEdit,
        )
    }
}
pub(crate) fn family(kind: NativeMediaKind) -> Option<&'static str> {
    super::protocol::media_kind(kind).editable_field()
}

pub(crate) fn observe(
    value: &Value,
    bot: &str,
    chat: &str,
    thread: Option<&str>,
    message: &str,
    kind: NativeMediaKind,
) -> Result<Observation, Error> {
    let observed = cmaeg_telegram::media::observe_media(
        value,
        bot,
        chat,
        thread,
        message,
        super::protocol::media_kind(kind),
    )?;
    Ok(Observation {
        snapshot: Snapshot {
            kind,
            files: observed
                .files
                .into_iter()
                .map(|file| FileFact {
                    id: file.id,
                    locator: file.locator,
                    filename: file.filename,
                    mime: file.mime,
                    size: file.size,
                    width: file.width,
                    height: file.height,
                    metadata: file.metadata,
                })
                .collect(),
            caption: observed.caption,
            content: String::new(),
            presentation: Some(super::media_presentation::retained(observed.presentation)),
        },
        eligible: observed.eligible,
    })
}

pub(crate) fn snapshot(
    value: &Value,
    bot: &str,
    chat: &str,
    thread: Option<&str>,
    message: &str,
    kind: NativeMediaKind,
) -> Result<Snapshot, Error> {
    let observed = observe(value, bot, chat, thread, message, kind)?;
    if observed.eligible {
        Ok(observed.snapshot)
    } else {
        Err(Error::Unconfirmed)
    }
}
