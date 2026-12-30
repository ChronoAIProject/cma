use mongodb::bson::{doc, DateTime, Document};
use serde::{Deserialize, Serialize};

use crate::{
    rules::{
        preview_key_fields, retained_send, send_key_fields, Audience, AudienceCount, CommandRecord,
        ConfirmedPreview,
    },
    service::{AdminAudience, NotificationLink},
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
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(super) enum ItemAudience {
    Direct(String),
    Broadcast(i64),
}

#[derive(Serialize, Deserialize)]
pub(super) struct AdminItem {
    #[serde(rename = "_id")]
    pub id: String,
    pub position: i64,
    pub sender: String,
    pub audience: ItemAudience,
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

impl PreviewRow {
    // formal: core — Bind the observed count to the retained target and cutoff. | service::AdminAudience::at
    pub(super) fn observation(&self, recipients: u64) -> ConfirmedPreview<'_> {
        ConfirmedPreview {
            administrator: &self.actor,
            count: AudienceCount {
                audience: self.target.at(self.cutoff),
                recipients,
            },
            expires_at: self.expires_at.timestamp_millis().div_euclid(1000),
        }
    }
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
}

impl From<Audience<'_>> for ItemAudience {
    // formal: no decision — Encode the same audience variant and value returned by the send rule.
    fn from(audience: Audience<'_>) -> Self {
        match audience {
            Audience::Direct(subject) => Self::Direct(subject.into()),
            Audience::Broadcast(cutoff) => Self::Broadcast(cutoff),
        }
    }
}
