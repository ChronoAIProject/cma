//! Native modal schema and opaque controls; business identifiers stay on the card.
use super::{Card, Error};
use cmaeg_core::message::{FormField, OutboundMessage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authority {
    pub block: usize,
    pub schema_sha256: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    pub interaction: String,
    pub guild: Option<String>,
    pub expires_at: i64,
    /// Claim precedes HTTP. Unknown writes must never repeat the callback.
    pub dispatched: bool,
}

pub(crate) fn schema(message: &OutboundMessage) -> Result<(usize, &str, &[FormField]), Error> {
    cmaeg_discord::discord::form::schema(message).map_err(|_| Error::Denied)
}
pub(crate) fn authority(message: &OutboundMessage) -> Result<Authority, Error> {
    let (block, _, _) = schema(message)?;
    let bytes = serde_json::to_vec(&message.blocks[block]).map_err(|_| Error::Denied)?;
    Ok(Authority {
        block,
        schema_sha256: format!("{:x}", Sha256::digest(bytes)),
    })
}
pub(crate) fn decode(custom: &str, prefix: &str) -> Result<(String, u64, String), Error> {
    if custom.len() > 100 {
        return Err(Error::Denied);
    }
    let parts: Vec<_> = custom.split(':').collect();
    if parts.len() != 4 || parts[0] != prefix {
        return Err(Error::Denied);
    }
    let id = uuid::Uuid::parse_str(parts[1]).map_err(|_| Error::Denied)?;
    let revision = parts[2].parse::<u64>().map_err(|_| Error::Denied)?;
    if id.get_version_num() != 4
        || id.simple().to_string() != parts[1]
        || revision == 0
        || revision.to_string() != parts[2]
    {
        return Err(Error::Denied);
    }
    Ok((id.to_string(), revision, parts[3].into()))
}
pub(crate) fn button(card: &Card) -> Result<Value, Error> {
    cmaeg_discord::discord::form::button(&card.message, &card.id, card.revision)
        .map_err(|_| Error::Denied)
}
pub(crate) fn modal(card: &Card, launch: &Launch) -> Result<Value, Error> {
    cmaeg_discord::discord::form::modal(&card.message, &card.id, card.revision, &launch.interaction)
        .map_err(|_| Error::Denied)
}
pub(crate) fn valid(card: &Card) -> bool {
    let form = card
        .discord
        .as_ref()
        .and_then(|identity| identity.form.as_ref());
    let Some(form) = form else {
        return card.discord_form_launch.is_none()
            && card
                .consumed
                .as_ref()
                .is_none_or(|click| click.form_launch.is_none());
    };
    let Ok(expected) = authority(&card.message) else {
        return false;
    };
    form.block == expected.block
        && form.schema_sha256 == expected.schema_sha256
        && card.discord_form_launch.as_ref().is_none_or(|launch| {
            cmaeg_core::channel::valid_discord_id(&launch.interaction)
                && launch
                    .guild
                    .as_ref()
                    .is_none_or(|id| cmaeg_core::channel::valid_discord_id(id))
                && launch.expires_at > 0
                && launch.expires_at <= card.expires_at
        })
        && card.consumed.as_ref().is_none_or(|click| {
            click.selection.is_none()
                && click.action == form.block
                && card.discord_form_launch.as_ref().is_some_and(|launch| {
                    launch.dispatched && click.form_launch.as_ref() == Some(&launch.interaction)
                })
                && click.submitted.as_ref().is_some_and(|submitted| {
                    super::discord_form_values::valid(&card.message, submitted)
                })
        })
}

pub(crate) use cmaeg_discord::discord::form::report;
