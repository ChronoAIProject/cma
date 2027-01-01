use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ring::hmac;
use serde::{Deserialize, Serialize};

use crate::{
    inbox::{inbox_token_length_allowed, plan_page_token_fields, InboxPositions, InboxSnapshot},
    service::SendError,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PageToken {
    pub subject: String,
    pub administrator: u64,
    pub personal: u64,
    pub before: Option<PageBoundary>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PageBoundary {
    pub seconds: u32,
    pub increment: u32,
    pub id: String,
}

impl PageToken {
    // formal: no decision — Borrow the authenticated token subject and both observed marks.
    pub(super) fn snapshot(&self) -> InboxSnapshot<'_> {
        InboxSnapshot {
            subject: &self.subject,
            positions: InboxPositions {
                administrator: self.administrator,
                personal: self.personal,
            },
        }
    }
}

pub(super) struct PageTokens(hmac::Key);

impl PageTokens {
    // formal: no decision — Bind the configured key to the existing HMAC-SHA256 library port.
    pub(super) fn new(key: &[u8; 32]) -> Self {
        Self(hmac::Key::new(hmac::HMAC_SHA256, key))
    }

    // formal: core — Authenticate the exact serialized page payload. | standard HMAC | The library signs the projected subject, paired marks and boundary. | inbox::plan_page_token_fields
    pub(super) fn encode(&self, token: &PageToken) -> Result<String, SendError> {
        let snapshot = token.snapshot();
        let fields = plan_page_token_fields(snapshot, token.before.as_ref());
        #[derive(Serialize)]
        struct Wire<'a> {
            subject: &'a str,
            administrator: u64,
            personal: u64,
            before: Option<&'a PageBoundary>,
        }
        let body = serde_json::to_vec(&Wire {
            subject: fields.subject,
            administrator: fields.administrator,
            personal: fields.personal,
            before: fields.before,
        })
        .map_err(|_| SendError::Corrupt)?;
        let tag = hmac::sign(&self.0, &body);
        Ok(format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(body),
            URL_SAFE_NO_PAD.encode(tag.as_ref())
        ))
    }

    // formal: core — Enforce the token size bound before parsing and verifying the exact serialized payload. | standard HMAC | The library verdict precedes decoding of the original payload. | inbox::inbox_token_length_allowed
    pub(super) fn decode(&self, wire: &str) -> Result<PageToken, SendError> {
        if !inbox_token_length_allowed(wire.len()) {
            return Err(SendError::Invalid);
        }
        let (body, tag) = wire.split_once('.').ok_or(SendError::Invalid)?;
        let body = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| SendError::Invalid)?;
        let tag = URL_SAFE_NO_PAD
            .decode(tag)
            .map_err(|_| SendError::Invalid)?;
        hmac::verify(&self.0, &body, &tag).map_err(|_| SendError::Invalid)?;
        serde_json::from_slice(&body).map_err(|_| SendError::Invalid)
    }
}
