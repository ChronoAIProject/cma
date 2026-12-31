use super::*;
use crate::rules::bot_worker_rules::{
    append_cleanup_route_key, created_channel_matches, created_routes_match, earlier_route_expiry,
};

use crate::rules::bot_workflow::{
    bot_cleanup_confirmed, bot_cleanup_deleted, bot_cleanup_route_key, bot_credential_slot,
    bot_requires_relay, BotKeyPurpose, CredentialSlot,
};

impl BotWorker {
    // formal: core — Apply the create and exact channel readback rules, then follow the original connection or relay path. | rules::bot_workflow::bot_requires_relay
    pub(super) async fn create(&self, bot: &mut Bot) -> Result<(), BotError> {
        self.step(bot, "verify_external_bot").await?;
        self.provider.verify(bot).await?;
        let secrets = self.mint_pair(bot, false).await?;
        self.effect(bot, "create_channel").await?;
        let current = self.provider.create_channel(bot, &secrets).await?;
        if !created_channel_matches(
            &bot.record_id,
            &current.channel.record_id,
            channel_uses_credentials(&current, &bot.resources.credentials),
        ) {
            return Err(BotError::Unavailable);
        }
        bot.resources.channel = Some(current.channel.clone());
        self.settled(bot).await?;
        if !bot_requires_relay(bot.request.connection_ref.as_deref()) {
            return self
                .service
                .complete(bot, &self.holder, BotState::Active)
                .await;
        }
        self.effect(bot, "set_callback").await?;
        self.provider
            .set_callback(bot, &current.route_key_id, &current.channel.callback_url)
            .await?;
        self.settled(bot).await?;
        self.effect(bot, "create_route").await?;
        bot.resources.route_id = Some(
            self.provider
                .create_route(bot, &current.route_key_id)
                .await?,
        );
        self.settled(bot).await?;
        self.effect(bot, "attach_route").await?;
        let current = self
            .provider
            .configure_channel(bot, &current, &bot.resources.credentials, None, true)
            .await?;
        if !created_routes_match(
            channel_uses_credentials(&current, &bot.resources.credentials),
            bot.resources.route_id.as_deref(),
            &current.route_ids,
        ) {
            return Err(BotError::Unavailable);
        }
        bot.resources.channel = Some(current.channel);
        self.settled(bot).await?;
        self.service
            .complete(bot, &self.holder, BotState::Active)
            .await
    }
    // formal: core — Retain the minted key in the selected slot and preserve the credential checkpoint order. | rules::bot_workflow::bot_requires_relay
    pub(super) async fn mint_pair(
        &self,
        bot: &mut Bot,
        replacement: bool,
    ) -> Result<BotSecrets, BotError> {
        self.effect(bot, "mint_agent_key").await?;
        let agent = self.provider.mint(bot, BotKeyRole::Agent).await?;
        let keys = keys_mut(bot, replacement)?;
        keys.agent_key_id = Some(agent.id);
        keys.agent_key_hash = Some(agent.value.sha256());
        keys.expires_at = Some(agent.expires_at.clone());
        self.settled(bot).await?;
        if !bot_requires_relay(bot.request.connection_ref.as_deref()) {
            self.step(bot, "keys_minted").await?;
            return Ok(BotSecrets {
                agent: agent.value,
                route: None,
            });
        }
        self.effect(bot, "mint_route_key").await?;
        let route = self.provider.mint(bot, BotKeyRole::Route).await?;
        let keys = keys_mut(bot, replacement)?;
        keys.route_key_id = Some(route.id);
        keys.route_key_hash = Some(route.value.sha256());
        // Both timestamps are validated by the issuing adapter. Keep the first
        // expiry so renewal can never extend the older key's apparent lifetime.
        let agent_expiry = seconds_from_rfc3339(&agent.expires_at).ok_or(BotError::Unavailable)?;
        let route_expiry = seconds_from_rfc3339(&route.expires_at).ok_or(BotError::Unavailable)?;
        if earlier_route_expiry(agent_expiry, route_expiry) {
            keys.expires_at = Some(route.expires_at);
        }
        self.settled(bot).await?;
        self.step(bot, "keys_minted").await?;
        Ok(BotSecrets {
            agent: agent.value,
            route: Some(route.value),
        })
    }
    // formal: core — Select only discovered and retained route keys, then confirm channel and key absence before completion. | rules::bot_workflow::bot_cleanup_confirmed
    pub(super) async fn cleanup(&self, bot: &mut Bot) -> Result<(), BotError> {
        self.step(bot, "recover_channel_for_deletion").await?;
        if let Some(channel) = self.provider.channel(bot).await? {
            bot.resources.channel = Some(channel.channel.clone());
            self.effect(bot, "delete_channel").await?;
            self.provider.delete_channel(bot, &channel).await?;
            bot.resources.channel = None;
            self.settled(bot).await?;
        }
        bot.resources.channel = None;
        self.step(bot, "discover_owned_keys").await?;
        let keys = self.provider.keys(bot).await?;
        let mut route_keys: Vec<_> = keys
            .iter()
            .filter_map(|key| {
                let role = match key.role {
                    BotKeyRole::Agent => BotKeyPurpose::Agent,
                    BotKeyRole::Route => BotKeyPurpose::Route,
                };
                bot_cleanup_route_key(role, &key.id).map(str::to_owned)
            })
            .collect();
        append_cleanup_route_key(
            &mut route_keys,
            bot.resources.credentials.route_key_id.as_deref(),
        );
        append_cleanup_route_key(
            &mut route_keys,
            bot.resources
                .replacement
                .as_ref()
                .and_then(|keys| keys.route_key_id.as_deref()),
        );
        if bot_requires_relay(bot.request.connection_ref.as_deref()) {
            self.effect(bot, "delete_routes").await?;
            self.provider.delete_routes(bot, &route_keys).await?;
            bot.resources.route_id = None;
            self.settled(bot).await?;
        }
        bot.resources.route_id = None;
        for key in keys {
            self.effect(bot, "revoke_owned_key").await?;
            self.provider.revoke(bot, &key.id).await?;
            self.settled(bot).await?;
        }
        self.step(bot, "verify_cleanup").await?;
        let channel_present = self.provider.channel(bot).await?.is_some();
        let key_count = if channel_present {
            None
        } else {
            Some(self.provider.keys(bot).await?.len())
        };
        if !bot_cleanup_confirmed(channel_present, key_count) {
            return Err(BotError::Unavailable);
        }
        bot.resources = BotResources::default();
        let state =
            if bot_cleanup_deleted(bot.work.as_ref().map(|work| project_job(work.operation))) {
                BotState::Deleted
            } else {
                bot.state.clone()
            };
        self.service.complete(bot, &self.holder, state).await
    }
}
// formal: core — Select exactly the requested current or replacement credential field. | rules::bot_workflow::bot_credential_slot
fn keys_mut(bot: &mut Bot, replacement: bool) -> Result<&mut BotCredentialSet, BotError> {
    match bot_credential_slot(replacement) {
        CredentialSlot::Current => Ok(&mut bot.resources.credentials),
        CredentialSlot::Replacement => bot.resources.replacement.as_mut().ok_or(BotError::Conflict),
    }
}
