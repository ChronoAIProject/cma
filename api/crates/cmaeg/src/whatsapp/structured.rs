//! Static contact/location replies retain the original private event destination.
use super::{Client, Error};
use crate::{channels::resolver::ResolvedChannel, records::RecordClient};
use cmaeg_core::{
    activity::{ConversationKind, SourceKind},
    channel::WhatsappCredentials,
    message::StructuredContent,
    seal::{EventRefPayload, MasterKeyRing, ReplyAddress},
};
use reqwest::Method;
use serde_json::Value;
use std::sync::Arc;

pub(crate) async fn authorized(
    records: RecordClient,
    keys: Arc<MasterKeyRing>,
    channel: &ResolvedChannel,
    event: &EventRefPayload,
) -> bool {
    let ReplyAddress::Whatsapp {
        app_id,
        waba_id,
        phone_number_id,
        recipient_id,
        ..
    } = &event.reply
    else {
        return false;
    };
    if super::credentials(&channel.definition, &event.reply)
        .is_none_or(|credentials| credentials.validate().is_err())
    {
        return false;
    }
    let Ok(plan) =
        crate::turns::routed::retained_received_source(records, keys, channel, event).await
    else {
        return false;
    };
    matches!(&plan.activity.source, SourceKind::Whatsapp { app_id: app, waba_id: account, phone_number_id: phone }
        if app == app_id && account == waba_id && phone == phone_number_id)
        && plan.activity.conversation.kind == ConversationKind::Private
        && plan.activity.conversation.id == *recipient_id
        && plan.activity.conversation.thread_id.is_none()
        && plan.activity.actor.id == *recipient_id
}

/// Prepared before the durable send gate; no arbitrary JSON or recipient override.
pub(crate) struct PreparedStructured {
    phone: String,
    recipient: String,
    body: Value,
}

impl PreparedStructured {
    pub(crate) fn new(
        phone: &str,
        recipient: &str,
        parent: &str,
        content: &StructuredContent,
    ) -> Result<Self, Error> {
        let body = cmaeg_whatsapp::whatsapp::structured::payload(phone, recipient, parent, content)
            .map_err(|_| Error::Invalid)?;
        Ok(Self {
            phone: phone.into(),
            recipient: recipient.into(),
            body,
        })
    }
}

impl Client {
    /// One Graph attempt. Original receipt tracking and replay belong to delivery.
    pub(crate) async fn send_structured(
        &self,
        credentials: &WhatsappCredentials,
        prepared: PreparedStructured,
    ) -> Result<String, Error> {
        credentials.validate().map_err(|_| Error::Invalid)?;
        let result = self
            .call(
                Method::POST,
                Self::endpoint(&format!("{}/messages", prepared.phone))?,
                credentials.access_token.as_str(),
                Some(prepared.body),
            )
            .await?;
        Self::message_identity(&result, &prepared.recipient)
    }
}
