use super::*;
use crate::rules::bot_worker_rules::{
    append_cleanup_route_key, created_channel_matches, created_routes_match, earlier_route_expiry,
};

impl BotWorker {
    // Proof open — Channel and route readback rules are verified. Legacy credentials and awaited create, callback and attachment effects still need correspondence.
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
        if bot.request.connection_ref.is_some() {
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
    // Proof open — Earlier expiry is verified. The provider mint results, retained key fields, timestamp parsing and checkpoint order still need correspondence.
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
        if bot.request.connection_ref.is_some() {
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
    // Proof open — Retained route-key insertion is verified. The legacy Bot record and awaited provider inventory still need exact projection and effect ordering.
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
            .filter(|key| key.role == BotKeyRole::Route)
            .map(|key| key.id.clone())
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
        if bot.request.connection_ref.is_none() {
            self.effect(bot, "delete_routes").await?;
            let outcome = self.provider.delete_routes(bot, &route_keys).await?;
            if outcome == BotRemovalOutcome::Complete {
                bot.resources.route_id = None;
            }
            self.finish_removal(bot, outcome).await?;
        }
        bot.resources.route_id = None;
        for key in keys {
            self.effect(bot, "revoke_owned_key").await?;
            let outcome = self.provider.revoke(bot, &key.id).await?;
            self.finish_removal(bot, outcome).await?;
        }
        self.step(bot, "verify_cleanup").await?;
        if self.provider.channel(bot).await?.is_some() || !self.provider.keys(bot).await?.is_empty()
        {
            return Err(BotError::Unavailable);
        }
        bot.resources = BotResources::default();
        let state = if bot
            .work
            .as_ref()
            .is_some_and(|work| work.operation == BotOperation::Delete)
        {
            BotState::Deleted
        } else {
            bot.state.clone()
        };
        self.service.complete(bot, &self.holder, state).await
    }
}
// Proof open — Prove which field of the legacy mutable Bot is returned and preserve the missing replacement refusal.
fn keys_mut(bot: &mut Bot, replacement: bool) -> Result<&mut BotCredentialSet, BotError> {
    if replacement {
        bot.resources.replacement.as_mut().ok_or(BotError::Conflict)
    } else {
        Ok(&mut bot.resources.credentials)
    }
}
