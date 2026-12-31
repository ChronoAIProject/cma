use super::*;
use crate::rules::bot_worker_rules::{
    reconcile_bot_route, replacement_generation, revoke_old_bot_key,
};
use crate::rules::provider_readback::{rotation_readback, RotationReadback};

impl BotWorker {
    // Proof open — The replacement generation and relay route gate are verified. The legacy stored credentials and async recovery sequence still need correspondence.
    pub(super) async fn rotate(&self, bot: &mut Bot) -> Result<(), BotError> {
        let fresh = bot
            .work
            .as_ref()
            .is_some_and(|work| work.step == "admitted");
        self.step(bot, "read_rotation_channel").await?;
        let current = self
            .provider
            .channel(bot)
            .await?
            .ok_or(BotError::Unavailable)?;
        let replacement = bot
            .resources
            .replacement
            .clone()
            .ok_or(BotError::Conflict)?;
        let retained = &bot.resources.credentials;
        match rotation_readback(
            (
                replacement.agent_key_hash.as_deref(),
                replacement.route_key_id.as_deref(),
            ),
            (
                retained.agent_key_hash.as_deref(),
                retained.route_key_id.as_deref(),
            ),
            &current.agent_key_hash,
            &current.route_key_id,
        ) {
            RotationReadback::FinishReplacement => {
                // A prior worker committed the replacement but lost its reply or
                // claim. Recover without requiring the lost plaintext credential.
                return self.finish_rotation(bot, current, replacement).await;
            }
            RotationReadback::ContinueFromRetained => {}
            RotationReadback::Foreign => return Err(BotError::Unavailable),
        }
        if !fresh {
            self.effect(bot, "restore_retained_binding").await?;
            let restored = self
                .provider
                .configure_channel(
                    bot,
                    &current,
                    &bot.resources.credentials,
                    None,
                    bot.state == BotState::Active,
                )
                .await?;
            if !channel_uses_credentials(&restored, &bot.resources.credentials) {
                return Err(BotError::Unavailable);
            }
            bot.resources.channel = Some(restored.channel);
            self.settled(bot).await?;
            if reconcile_bot_route(
                bot.state != BotState::Disabled,
                bot.request.connection_ref.is_some(),
            ) {
                self.effect(bot, "restore_retained_route_key").await?;
                self.provider
                    .set_route_key(
                        bot,
                        bot.resources
                            .route_id
                            .as_deref()
                            .ok_or(BotError::Unavailable)?,
                        bot.resources
                            .credentials
                            .route_key_id
                            .as_deref()
                            .ok_or(BotError::Unavailable)?,
                    )
                    .await?;
                self.settled(bot).await?;
            }
            self.retire_unused_keys(bot, &bot.resources.credentials.clone())
                .await?;
            bot.resources.replacement = Some(BotCredentialSet::default());
            bot.generation = replacement_generation(bot.generation).ok_or(BotError::Conflict)?;
            bot.work.as_mut().ok_or(BotError::Conflict)?.generation = bot.generation;
            self.step(bot, "replacement_reset").await?;
        }
        let secrets = self.mint_pair(bot, true).await?;
        let replacement = bot
            .resources
            .replacement
            .clone()
            .ok_or(BotError::Conflict)?;
        let current = self
            .provider
            .channel(bot)
            .await?
            .ok_or(BotError::Unavailable)?;
        if bot.request.connection_ref.is_none() {
            self.effect(bot, "set_replacement_callback").await?;
            self.provider
                .set_callback(
                    bot,
                    replacement
                        .route_key_id
                        .as_deref()
                        .ok_or(BotError::Unavailable)?,
                    &current.channel.callback_url,
                )
                .await?;
            self.settled(bot).await?;
        }
        self.effect(bot, "replace_channel_keys").await?;
        let changed = self
            .provider
            .configure_channel(
                bot,
                &current,
                &replacement,
                Some(&secrets),
                bot.state == BotState::Active,
            )
            .await?;
        if !channel_uses_credentials(&changed, &replacement) {
            return Err(BotError::Unavailable);
        }
        bot.resources.channel = Some(changed.channel.clone());
        self.settled(bot).await?;
        self.finish_rotation(bot, changed, replacement).await
    }
    // Proof open — The relay route gate is verified. BotChannelObservation and the awaited provider readback and settlement still need correspondence.
    async fn finish_rotation(
        &self,
        bot: &mut Bot,
        current: BotChannelObservation,
        replacement: BotCredentialSet,
    ) -> Result<(), BotError> {
        // Reconcile even after a successful channel read: another interrupted
        // request may have reached the provider before failing its record write.
        self.effect(bot, "reconcile_replacement_binding").await?;
        let current = self
            .provider
            .configure_channel(
                bot,
                &current,
                &replacement,
                None,
                bot.state == BotState::Active,
            )
            .await?;
        if !channel_uses_credentials(&current, &replacement) {
            return Err(BotError::Unavailable);
        }
        bot.resources.channel = Some(current.channel);
        self.settled(bot).await?;
        if reconcile_bot_route(
            bot.state != BotState::Disabled,
            bot.request.connection_ref.is_some(),
        ) {
            self.effect(bot, "replace_route_key").await?;
            self.provider
                .set_route_key(
                    bot,
                    bot.resources
                        .route_id
                        .as_deref()
                        .ok_or(BotError::Unavailable)?,
                    replacement
                        .route_key_id
                        .as_deref()
                        .ok_or(BotError::Unavailable)?,
                )
                .await?;
            self.settled(bot).await?;
        }
        self.retire_unused_keys(bot, &replacement).await?;
        bot.resources.credentials = replacement;
        bot.resources.replacement = None;
        self.service
            .complete(bot, &self.holder, bot.state.clone())
            .await
    }
    // Proof open — Key exclusion is verified. The BotExternal inventory and route readback still need exact custody and revocation sequence correspondence.
    pub(super) async fn retire_unused_keys(
        &self,
        bot: &mut Bot,
        retained: &BotCredentialSet,
    ) -> Result<(), BotError> {
        let active_route_key =
            if bot.state == BotState::Disabled && bot.request.connection_ref.is_none() {
                self.step(bot, "read_retained_route_key").await?;
                self.provider.active_route_key(bot).await?
            } else {
                None
            };
        self.step(bot, "discover_obsolete_keys").await?;
        let keys = self.provider.keys(bot).await?;
        for key in keys {
            if revoke_old_bot_key(
                &key.id,
                retained.agent_key_id.as_deref(),
                retained.route_key_id.as_deref(),
                active_route_key.as_deref(),
            ) {
                self.effect(bot, "revoke_obsolete_key").await?;
                let outcome = self.provider.revoke(bot, &key.id).await?;
                self.finish_removal(bot, outcome).await?;
            }
        }
        Ok(())
    }
}
