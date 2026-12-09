//! Official regional message endpoints, with exact sender/destination receipts.
use super::{Client, Error};
use crate::delivery::render::lark::{self, TextKind};
use crate::tools::message_effects::lark_ledger::Reaction;
use cmaeg_core::{
    channel::{lark_resources::safe_id, Secret},
    seal::native_lark_effect::NativeLarkEffectAuthority,
};
use cmaeg_lark::native_lark::effect_receipts::exact_message;
use reqwest::Method;
use serde_json::{json, Value};

impl Client {
    pub(crate) async fn effect_message(
        &self,
        token: &Secret,
        authority: &NativeLarkEffectAuthority,
        editing: bool,
    ) -> Result<Option<TextKind>, Error> {
        let value = self
            .call(
                &authority.reply.identity,
                Method::GET,
                &format!("{}?user_id_type=open_id", path(authority)),
                Some(token),
                None,
            )
            .await?;
        let rows = value
            .pointer("/data/items")
            .and_then(Value::as_array)
            .filter(|rows| rows.len() == 1)
            .ok_or(Error::Rejected)?;
        if !exact_message(&rows[0], authority, editing) {
            return Err(Error::Rejected);
        }
        Ok(match rows[0]["msg_type"].as_str() {
            Some("text") => Some(TextKind::Text),
            Some("post") => Some(TextKind::Post),
            _ => None,
        })
    }
    pub(crate) async fn effect_delete(
        &self,
        token: &Secret,
        authority: &NativeLarkEffectAuthority,
    ) -> Result<(), Error> {
        if !authority.confirmed() {
            return Err(Error::Invalid);
        }
        self.call(
            &authority.reply.identity,
            Method::DELETE,
            &path(authority),
            Some(token),
            None,
        )
        .await?;
        Ok(())
    }
    pub(crate) async fn effect_edit(
        &self,
        token: &Secret,
        authority: &NativeLarkEffectAuthority,
        text: &str,
        kind: TextKind,
    ) -> Result<(), Error> {
        if !authority.editable() || text.is_empty() || text.len() > 28 * 1024 {
            return Err(Error::Invalid);
        }
        let (_, content) = lark::content(text, Some(kind));
        let encoded = content.to_string();
        if encoded.len() > 28 * 1024 {
            return Err(Error::Invalid);
        }
        let value = self
            .call(
                &authority.reply.identity,
                Method::PUT,
                &path(authority),
                Some(token),
                Some(json!({"msg_type":kind.as_str(),"content":encoded})),
            )
            .await?;
        if !exact_message(&value["data"], authority, true)
            || value["data"]["msg_type"] != kind.as_str()
            || value
                .pointer("/data/body/content")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .is_none_or(|body| !lark::matches_content(kind, &content, &body))
        {
            return Err(Error::Unconfirmed);
        }
        Ok(())
    }
    pub(crate) async fn effect_react(
        &self,
        token: &Secret,
        authority: &NativeLarkEffectAuthority,
        emoji: &str,
    ) -> Result<Reaction, Error> {
        let value = self
            .call(
                &authority.reply.identity,
                Method::POST,
                &format!("{}/reactions", path(authority)),
                Some(token),
                Some(json!({"reaction_type":{"emoji_type":emoji}})),
            )
            .await?;
        reaction(&value, authority, emoji).ok_or(Error::Unconfirmed)
    }
    pub(crate) async fn effect_clear(
        &self,
        token: &Secret,
        authority: &NativeLarkEffectAuthority,
        previous: &Reaction,
    ) -> Result<(), Error> {
        if !safe_id(&previous.id, 512) {
            return Err(Error::Invalid);
        }
        let value = self
            .call(
                &authority.reply.identity,
                Method::DELETE,
                &format!("{}/reactions/{}", path(authority), previous.id),
                Some(token),
                None,
            )
            .await?;
        if reaction(&value, authority, &previous.emoji).is_none_or(|r| r.id != previous.id) {
            return Err(Error::Unconfirmed);
        }
        Ok(())
    }
}
fn path(a: &NativeLarkEffectAuthority) -> String {
    format!("/open-apis/im/v1/messages/{}", a.reply.message_id)
}
fn reaction(value: &Value, a: &NativeLarkEffectAuthority, emoji: &str) -> Option<Reaction> {
    cmaeg_lark::native_lark::effect_receipts::reaction_id(value, a, emoji).map(|id| Reaction {
        id: id.into(),
        emoji: emoji.into(),
    })
}
