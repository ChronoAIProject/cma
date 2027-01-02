use super::{
    nyxid::{complete, identifier, NyxidClient, ScopedInventory},
    EffectAdmission,
};
use crate::rules::provider_inventory::{provider_key_readback, KeyReadback, ProviderKeyFacts};
use crate::rules::provider_keys::{bot_key_role_word, key_candidate_positions};
use crate::rules::provider_observation::route_key_in_use;
use crate::rules::provider_readback::observed_expiry_matches;
use crate::rules::removal_inventory::{
    removal_decision, InventoryEndpoint, InventoryOwner, RemovalDecision, RemovalInventory,
};
use crate::rules::transport::{callback_readback_matches, KeyRole};
use layer2_core::bots::{Bot, BotError, BotKeyRef, BotKeyRole, BotRemoval, BotRemovalOutcome};
use layer2_core::resource_access::ResourceOwner;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Keys {
    keys: Vec<Key>,
}
#[derive(Deserialize)]
pub struct Key {
    pub id: String,
    pub name: String,
    pub is_active: bool,
    pub scopes: String,
    pub allowed_service_ids: Vec<String>,
    pub allowed_node_ids: Vec<String>,
    pub allow_all_services: bool,
    pub allow_all_nodes: bool,
    #[serde(default)]
    pub allow_auto_connected_services: bool,
    pub credential_source: Value,
    pub callback_url: Option<String>,
    pub expires_at: Option<String>,
    pub platform: Option<String>,
    pub purpose: String,
    pub scheduled_write_enabled: bool,
    #[serde(default)]
    pub bindings_count: u64,
}
// Proof open — BSON DateTime and str::split_once supply the exact millisecond and fraction observations.
pub fn matches_expiry(observed: Option<&str>, requested: &str) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    // Bot creation sends whole seconds. Check the raw fraction as well as
    // BSON's parsed milliseconds, which can truncate sub-millisecond changes.
    observed_expiry_matches(
        observed.split_once('.').map(|(_, fraction)| fraction),
        mongodb::bson::DateTime::parse_rfc3339_str(observed)
            .ok()
            .map(|value| value.timestamp_millis()),
        mongodb::bson::DateTime::parse_rfc3339_str(requested)
            .ok()
            .map(|value| value.timestamp_millis()),
    )
}
pub fn name(bot: &Bot, role: BotKeyRole) -> String {
    let role = match role {
        BotKeyRole::Agent => KeyRole::Agent,
        BotKeyRole::Route => KeyRole::Route,
    };
    format!(
        "cma:bot:{}:{}:{}",
        bot.bot_id,
        bot_key_role_word(role),
        bot.generation
    )
}
impl Key {
    // Proof open — Projects Serde JSON ownership and the retained Bot and key fields into the verified custody decision.
    fn require(&self, bot: &Bot) -> Result<BotKeyRole, BotError> {
        let node_ids: Vec<_> = self.allowed_node_ids.iter().map(String::as_str).collect();
        let state = provider_key_readback(
            &bot.bot_id,
            bot.generation,
            ProviderKeyFacts {
                id: &self.id,
                name: &self.name,
                owner_matches: cma_auth::auth::keys::owner_matches(
                    &self.credential_source,
                    &bot.resource_owner(),
                ),
                scope: &self.scopes,
                all_services: self.allow_all_services,
                all_nodes: self.allow_all_nodes,
                auto_connected_services: self.allow_auto_connected_services,
                purpose: &self.purpose,
                scheduled_write: self.scheduled_write_enabled,
                bindings: self.bindings_count,
                services: self.allowed_service_ids.len(),
                nodes: &node_ids,
                platform: self.platform.as_deref(),
            },
        );
        match state {
            KeyReadback::Accepted(KeyRole::Agent) => Ok(BotKeyRole::Agent),
            KeyReadback::Accepted(KeyRole::Route) => Ok(BotKeyRole::Route),
            KeyReadback::InvalidId => Err(BotError::Unavailable),
            KeyReadback::Forbidden => Err(BotError::Forbidden),
        }
    }
}
impl NyxidClient {
    // formal: core — Check the provider key IDs and retain the owner scope of their read. | rules::provider_inventory::complete_provider_inventory
    async fn key_inventory<'a>(
        &self,
        token: &str,
        bot: &'a Bot,
        owner: &'a ResourceOwner,
    ) -> Result<ScopedInventory<'a, Keys>, BotError> {
        let result: ScopedInventory<'_, Keys> = self
            .owner_inventory(token, bot, owner, InventoryEndpoint::Keys)
            .await?;
        complete(
            result.value.keys.len() as u64,
            result.value.keys.iter().map(|k| k.id.as_str()),
        )?;
        Ok(result)
    }

    // formal: core — Select the Bot namespace from complete owner inventory and validate each selected key in order. | rules::provider_keys::key_candidate_positions
    pub async fn owned_keys(&self, token: &str, bot: &Bot) -> Result<Vec<BotKeyRef>, BotError> {
        let owner = bot.resource_owner();
        let result = self.key_inventory(token, bot, &owner).await?;
        let keys = result.value.keys;
        let candidates: Vec<_> = keys
            .iter()
            .map(|key| (key.is_active, key.name.as_str()))
            .collect();
        let positions = key_candidate_positions(&candidates, &bot.bot_id, bot.generation);
        let mut owned = Vec::with_capacity(positions.len());
        for position in positions {
            let key = &keys[position];
            let role = key.require(bot)?;
            owned.push(BotKeyRef {
                id: key.id.clone(),
                role,
            });
        }
        Ok(owned)
    }
    // Proof open — Prove the exact requested identifier check and which refusal wins across reqwest readback, Serde decoding and the custody checks.
    pub async fn owned_key(&self, token: &str, bot: &Bot, id: &str) -> Result<Key, BotError> {
        identifier(id)?;
        let key: Key = self
            .json(token, Method::GET, &format!("/api/v1/api-keys/{id}"), None)
            .await?;
        key.require(bot)?;
        if key.id != id {
            return Err(BotError::Forbidden);
        }
        Ok(key)
    }
    // formal: core — Read the authorized provider inventory before confirming or attempting removal. | rules::removal_inventory::removal_decision
    pub async fn revoke_key(
        &self,
        token: &str,
        bot: &Bot,
        id: &str,
        admission: Option<&EffectAdmission>,
    ) -> Result<BotRemovalOutcome, BotError> {
        let target = BotRemoval::Key { id: id.to_owned() };
        match self.key_removal_needed(token, bot, id, admission).await? {
            false => Ok(BotRemovalOutcome::Complete),
            true => self.delete(token, bot, target).await,
        }
    }

    // formal: core — Confirm the retained key against fresh owner evidence before another send. | rules::removal_inventory::removal_decision
    pub(super) async fn retry_key_removal(
        &self,
        token: &str,
        bot: &Bot,
        id: &str,
        admission: Option<&EffectAdmission>,
    ) -> Result<BotRemovalOutcome, BotError> {
        let target = BotRemoval::Key { id: id.to_owned() };
        match self.key_removal_needed(token, bot, id, admission).await {
            Ok(false) => Ok(BotRemovalOutcome::Complete),
            Ok(true) => self.delete(token, bot, target).await,
            Err(_) => Ok(BotRemovalOutcome::Pending(target)),
        }
    }
    // formal: core — Compare the retained owner to the scope of the completed key read. | rules::removal_inventory::removal_decision
    pub(super) async fn key_removal_confirmed(
        &self,
        token: &str,
        bot: &Bot,
        id: &str,
    ) -> Result<bool, BotError> {
        identifier(id)?;
        let owner = bot.resource_owner();
        let keys = self.key_inventory(token, bot, &owner).await?;
        let ids: Vec<_> = keys.value.keys.iter().map(|key| key.id.as_str()).collect();
        Ok(matches!(
            removal_decision(
                None,
                match &owner {
                    ResourceOwner::Person { subject } => InventoryOwner::Person(subject.as_str()),
                    ResourceOwner::Organization { subject } =>
                        InventoryOwner::Organization(subject.as_str()),
                },
                id,
                Some(RemovalInventory {
                    owner: keys.owner,
                    total: ids.len() as u64,
                    ids: &ids,
                }),
            ),
            RemovalDecision::Complete
        ))
    }

    // formal: core — Read the exact key inventory and apply the removal and route custody rules. | rules::removal_inventory::removal_decision
    async fn key_removal_needed(
        &self,
        token: &str,
        bot: &Bot,
        id: &str,
        admission: Option<&EffectAdmission>,
    ) -> Result<bool, BotError> {
        if self.key_removal_confirmed(token, bot, id).await? {
            return Ok(false);
        }
        self.owned_key(token, bot, id).await?;
        if route_key_in_use(&self.routes_for_bot(token, bot).await?, id) {
            return Err(BotError::Forbidden);
        }
        if let Some(admission) = admission {
            admission.check(bot)?;
        }
        Ok(true)
    }
    // Proof open — The exact readback identity and URL rule is proved. Verify the
    // key role and lease projection and the reqwest and Serde effect sequence.
    pub async fn callback(
        &self,
        token: &str,
        bot: &Bot,
        id: &str,
        url: &str,
        admission: Option<&EffectAdmission>,
    ) -> Result<(), BotError> {
        let key = self.owned_key(token, bot, id).await?;
        if key.require(bot)? != BotKeyRole::Route || !key.is_active {
            return Err(BotError::Forbidden);
        }
        if let Some(admission) = admission {
            admission.check(bot)?;
        }
        let updated: Key = self
            .json(
                token,
                Method::PUT,
                &format!("/api/v1/api-keys/{id}"),
                Some(json!({"callback_url":url})),
            )
            .await?;
        if !callback_readback_matches(id, url, &updated.id, updated.callback_url.as_deref())
            || updated.require(bot)? != BotKeyRole::Route
        {
            return Err(BotError::Unavailable);
        }
        Ok(())
    }
}
