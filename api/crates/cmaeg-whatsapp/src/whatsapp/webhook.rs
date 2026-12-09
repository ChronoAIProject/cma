//! Normalized WhatsApp facts and identity helpers for authenticated messages.
use cmaeg_core::{channel::Source, ids::EventId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const MAX_MESSAGES: usize = 100;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Signature,
    Envelope,
    Message,
    TooMany,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Content {
    /// Token-free facts from an authenticated static Flow completion.
    Flow {
        card: String,
        revision: u64,
        context: String,
        fields: std::collections::BTreeMap<String, serde_json::Value>,
    },
    Text {
        text: String,
    },
    Media {
        caption: String,
        attachment: Box<cmaeg_core::activity::Attachment>,
    },
    Edit {
        target: String,
        text: String,
        media: Option<Box<cmaeg_core::activity::Attachment>>,
    },
    Revoke {
        target: String,
    },
    Reaction {
        target: String,
        emoji: String,
    },
    /// Only authenticated, bounded locators become candidates for card authority.
    Control {
        locator: String,
        context: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub id: String,
    pub sender: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub timestamp: i64,
    pub content: Content,
}

pub fn private_shape(value: &Value) -> bool {
    ["group_id", "group", "participant"]
        .iter()
        .all(|field| value.get(field).is_none())
        && value
            .get("recipient_type")
            .is_none_or(|kind| kind == "individual")
}

pub fn event_id(source: &Source, message_id: &str) -> Result<EventId, Error> {
    let Source::Whatsapp {
        app_id,
        waba_id,
        phone_number_id,
        ..
    } = source
    else {
        return Err(Error::Envelope);
    };
    let bytes = serde_json::to_vec(&(app_id, waba_id, phone_number_id, message_id))
        .map_err(|_| Error::Message)?;
    EventId::new(format!("whatsapp:{}", hex(&Sha256::digest(bytes)))).map_err(|_| Error::Message)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Message {
    pub fn conversation(&self) -> &str {
        self.group_id.as_deref().unwrap_or(&self.sender)
    }
}
