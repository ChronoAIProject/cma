use mongodb::bson::{doc, Bson, DateTime, Document};
use serde::{Deserialize, Serialize};

use crate::{
    rules::{
        audience_storage_fields, preview_key_fields, retained_send, send_key_fields,
        withdraw_key_fields, Audience, CommandRecord,
    },
    service::{
        admin_withdrawal_replay, AdminAudience, AdminWithdrawal, NotificationLink,
        RetainedWithdrawal, SendError,
    },
};

#[derive(Serialize, Deserialize)]
pub(super) struct PreviewRow {
    #[serde(rename = "_id")]
    pub key: Document,
    pub id: String,
    pub actor: String,
    pub target: AdminAudience,
    pub cutoff: i64,
    pub recipients: i64,
    pub expires_at: DateTime,
}

#[derive(Serialize, Deserialize)]
pub(super) struct CommandRow {
    #[serde(rename = "_id")]
    pub id: Document,
    pub actor: String,
    pub key: String,
    pub recipient: Option<String>,
    pub payload: String,
    pub item_id: String,
    pub recorded_at: DateTime,
    pub expires_at: DateTime,
}

#[derive(Serialize, Deserialize)]
pub(super) struct AdminItem {
    #[serde(rename = "_id")]
    pub id: String,
    pub position: i64,
    pub sender: String,
    pub audience: Document,
    pub text: String,
    pub link: Option<NotificationLink>,
    pub created_at: DateTime,
    pub expires_at: DateTime,
    pub withdrawn: bool,
}

// formal: core — Encode the verified administrator preview slot as BSON. | rules::preview_key_fields
pub(super) fn preview_key(actor: &str) -> Document {
    let (kind, actor) = preview_key_fields(actor);
    doc! { "kind": kind, "actor": actor }
}

// formal: core — Encode the verified administrator send key as BSON. | rules::send_key_fields
pub(super) fn command_key(actor: &str, key: &str) -> Document {
    let (kind, actor, key) = send_key_fields(actor, key);
    doc! { "kind": kind, "actor": actor, "key": key }
}

// formal: core — Encode the verified administrator withdrawal slot as BSON. | rules::withdraw_key_fields
pub(super) fn withdrawal_key(actor: &str, key: &str) -> Document {
    let (kind, actor, key) = withdraw_key_fields(actor, key);
    doc! { "kind": kind, "actor": actor, "key": key }
}

impl CommandRow {
    // formal: core — Supply the stored send fields and BSON expiry to the replay record rule. | rules::retained_send
    pub(super) fn observation(&self) -> CommandRecord<'_> {
        retained_send(
            &self.actor,
            &self.key,
            &self.payload,
            &self.item_id,
            self.expires_at.timestamp_millis(),
        )
    }

    // formal: core — Decode the retained tag and supply the actual audit fields to replay. | service::admin_withdrawal_replay
    pub(super) fn withdrawal_replay(
        &self,
        request: AdminWithdrawal<'_>,
    ) -> Result<Option<&str>, SendError> {
        admin_withdrawal_replay(
            request,
            Some(RetainedWithdrawal {
                kind: self.id.get_str("kind").map_err(|_| SendError::Corrupt)?,
                actor: &self.actor,
                key: &self.key,
                payload: &self.payload,
                item: &self.item_id,
                expires_at_millis: self.expires_at.timestamp_millis(),
            }),
        )
    }
}

// formal: core — Encode the selected audience tag and value as BSON. | rules::audience_storage_fields
pub(super) fn item_audience(audience: Audience<'_>) -> Document {
    let (kind, value) = audience_storage_fields(audience);
    let value = match value {
        Audience::Direct(subject) => Bson::String(subject.to_owned()),
        Audience::Broadcast(cutoff) => Bson::Int64(cutoff),
    };
    doc! { "kind": kind, "value": value }
}
