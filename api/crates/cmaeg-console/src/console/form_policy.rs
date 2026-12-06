//! Structural admission and partition choices from console forms.

use cmaeg_core::channel::{AdmissionPolicy, GroupAdmission, IdentityAdmission, PartitionKey};

use super::form_fields::NonSecretFields;

/// The admission fields shared by Telegram and relay forms.
pub fn admission(fields: &NonSecretFields) -> Result<AdmissionPolicy, &'static str> {
    match fields.text("admission") {
        "" | "all" => Ok(AdmissionPolicy::All {}),
        "allowlist" => Ok(AdmissionPolicy::Allowlist {
            sender_ids: fields.list("sender_ids"),
        }),
        "scoped" => Ok(AdmissionPolicy::Scoped {
            bot_messages: Default::default(),
            senders: identity(fields.text("senders"), fields.list("sender_ids"))?,
            chats: identity(fields.text("chats"), fields.list("chat_ids"))?,
            groups: match fields.text("groups") {
                "deny" => GroupAdmission::Deny,
                "all" => GroupAdmission::All,
                "mention" => GroupAdmission::Mention,
                "reply_to_bot" => GroupAdmission::ReplyToBot,
                "mention_or_reply_to_bot" => GroupAdmission::MentionOrReplyToBot,
                _ => return Err("Choose how groups are admitted."),
            },
        }),
        _ => Err("Choose an admission policy."),
    }
}

fn identity(mode: &str, ids: Vec<String>) -> Result<IdentityAdmission, &'static str> {
    match mode {
        "open" => Ok(IdentityAdmission::Open),
        "deny" => Ok(IdentityAdmission::Deny),
        "allowlist" => Ok(IdentityAdmission::Allowlist(ids)),
        _ => Err("Choose how senders and chats are admitted."),
    }
}

pub fn partition_key(value: &str) -> Option<PartitionKey> {
    Some(match value {
        "conversation_and_sender" => PartitionKey::ConversationAndSender,
        "conversation" => PartitionKey::Conversation,
        "thread" => PartitionKey::Thread,
        "fixed" => PartitionKey::Fixed,
        "event_subject" => PartitionKey::EventSubject,
        "per_event" => PartitionKey::PerEvent,
        _ => return None,
    })
}
