use mongodb::bson::{doc, DateTime, Document};
use serde::{Deserialize, Serialize};

use crate::{
    rules::{
        Audience, AudienceCount, CommandIdentity, CommandOperation, CommandRecord, ConfirmedPreview,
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

// formal: no decision — Encode the administrator's single preview slot.
pub(super) fn preview_key(actor: &str) -> Document {
    doc! { "kind": "preview", "actor": actor }
}

// formal: no decision — Encode the administrator and request key in the send key space.
pub(super) fn command_key(actor: &str, key: &str) -> Document {
    doc! { "kind": "send", "actor": actor, "key": key }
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
    // formal: no decision — Supply the stored request and result to the send replay rule.
    pub(super) fn observation(&self) -> CommandRecord<'_> {
        CommandRecord {
            identity: CommandIdentity {
                actor: &self.actor,
                operation: CommandOperation::Send,
                key: &self.key,
            },
            payload: &self.payload,
            item_id: &self.item_id,
            expires_at: self.expires_at.timestamp_millis().div_euclid(1000),
        }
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
