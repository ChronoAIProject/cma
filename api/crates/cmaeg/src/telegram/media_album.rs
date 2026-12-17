//! One bounded, ordered Bot API album; never an editable aggregate reference.
use super::{Error, MediaUpload, PreparedFile, TelegramClient, MAX_OUTBOUND_BYTES};
use cmaeg_core::{
    channel::Secret,
    message::{NativeMediaKind, MAX_NATIVE_ATTACHMENTS},
};
use http_body_util::BodyExt;
use reqwest::multipart::{Form, Part};

pub(crate) struct AlbumUpload {
    upload: MediaUpload,
    kinds: Vec<cmaeg_telegram::MediaKind>,
    captions: Vec<Option<String>>,
}

pub(crate) fn album_supported(kinds: &[NativeMediaKind]) -> bool {
    let kinds: Vec<_> = kinds
        .iter()
        .copied()
        .map(super::super::protocol::media_kind)
        .collect();
    cmaeg_telegram::album::album_supported(&kinds, MAX_NATIVE_ATTACHMENTS)
}

impl TelegramClient {
    pub(crate) async fn prepare_album(
        &self,
        chat: &str,
        thread: Option<&str>,
        kinds: Vec<NativeMediaKind>,
        files: Vec<PreparedFile>,
    ) -> Result<AlbumUpload, Error> {
        if !album_supported(&kinds)
            || kinds.len() != files.len()
            || !chat
                .parse::<i64>()
                .is_ok_and(|id| id != 0 && id.to_string() == chat)
            || thread.is_some_and(|id| {
                !id.parse::<i64>()
                    .is_ok_and(|n| n > 0 && n.to_string() == id)
            })
            || files.iter().any(|f| {
                f.bytes.is_empty()
                    || f.bytes.len() as u64 > MAX_OUTBOUND_BYTES
                    || f.caption.as_ref().is_some_and(|c| c.len() > 1024)
            })
            || files.iter().map(|f| f.bytes.len() as u64).sum::<u64>() > MAX_OUTBOUND_BYTES
        {
            return Err(Error::Rejected);
        }
        let kinds: Vec<_> = kinds
            .into_iter()
            .map(super::super::protocol::media_kind)
            .collect();
        let mut form = Form::new().text("chat_id", chat.to_owned());
        if let Some(thread) = thread {
            form = form.text("message_thread_id", thread.to_owned());
        }
        let mut media = Vec::with_capacity(files.len());
        let captions = files.iter().map(|f| f.caption.clone()).collect();
        for (index, (kind, file)) in kinds.iter().zip(files).enumerate() {
            let name = format!("attachment_{index}");
            let item = cmaeg_telegram::album::input_media(*kind, &name, file.caption.as_deref());
            let part = Part::bytes(file.bytes)
                .file_name(file.filename)
                .mime_str(&file.mime)
                .map_err(|_| Error::Rejected)?;
            form = form.part(name, part);
            media.push(item);
        }
        form = form.text(
            "media",
            serde_json::to_string(&media).map_err(|_| Error::Rejected)?,
        );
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
        Ok(AlbumUpload {
            upload: MediaUpload {
                method: "sendMediaGroup",
                chat: chat.to_owned(),
                thread: thread.map(str::to_owned),
                headers: request.headers().clone(),
                body,
            },
            kinds,
            captions,
        })
    }

    /// One attempt only. All members must be confirmed before acknowledging delivery.
    pub(crate) async fn send_album(
        &self,
        token: &Secret,
        bot: &str,
        album: AlbumUpload,
    ) -> Result<String, Error> {
        let chat = album.upload.chat.clone();
        let thread = album.upload.thread.clone();
        let value = self.send_upload(token, bot, album.upload).await?;
        cmaeg_telegram::album::confirm_album(
            &value,
            bot,
            &chat,
            thread.as_deref(),
            &album.kinds,
            &album.captions,
        )
    }
}
