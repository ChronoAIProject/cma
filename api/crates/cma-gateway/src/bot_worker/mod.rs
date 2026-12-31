//! Run admitted Bot work through the execution port.
use crate::rules::bot_worker_rules::{
    bot_recovery, bot_renewal_due, reconcile_bot_route, BotRecovery,
};
use crate::rules::provider_readback::channel_credentials_match;
use layer2_core::{
    bots::{
        Bot, BotChannelObservation, BotCredentialSet, BotError, BotExternal, BotKeyRole,
        BotOperation, BotRemovalOutcome, BotResources, BotSecrets, BotService, BotState,
    },
    seconds_from_rfc3339,
};
use std::{sync::Arc, time::SystemTime};

mod creation;
mod rotation;

#[cfg(test)]
mod execution_tests;

/// Check the observed channel against the retained Agent hash and Route key.
// formal: core — Project the Layer 2 BotChannelObservation and BotCredentialSet fields into the verified comparison. | rules::provider_readback::channel_credentials_match
pub fn channel_uses_credentials(
    observed: &BotChannelObservation,
    retained: &BotCredentialSet,
) -> bool {
    channel_credentials_match(
        retained.agent_key_hash.as_deref(),
        retained.route_key_id.as_deref(),
        &observed.agent_key_hash,
        &observed.route_key_id,
    )
}

pub struct BotWorker {
    pub(super) service: Arc<BotService>,
    pub(super) provider: Arc<dyn BotExternal>,
    pub(super) holder: String,
}
impl BotWorker {
    /// A previously admitted Bot renews its own expiring credentials. Adapters
    /// still verify the owner's current authority before each provider effect.
    // Proof open — The renewal window is verified. The saved Bot state, SystemTime and service readback still need correspondence.
    pub async fn run_due(&self, id: &str) -> Result<(), BotError> {
        let bot = self
            .service
            .load_for_worker(id)
            .await?
            .ok_or(BotError::NotFound)?;
        if bot.work.is_none() {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_err(|_| BotError::Unavailable)?
                .as_secs();
            if !bot_renewal_due(
                matches!(bot.state, BotState::Active | BotState::Disabled),
                now,
                bot.resources
                    .credentials
                    .expires_at
                    .as_deref()
                    .and_then(seconds_from_rfc3339),
            ) {
                return Ok(());
            }
            self.service.renew_for_worker(id, bot.owner).await?;
        }
        self.run(id).await
    }
    // formal: no decision — Keep the supplied service, execution port and holder.
    pub fn new(service: Arc<BotService>, provider: Arc<dyn BotExternal>, holder: String) -> Self {
        Self {
            service,
            provider,
            holder,
        }
    }
    // Proof open — The failure plan is verified. Legacy BotOperation and the async service and provider calls still need dispatch correspondence.
    pub async fn run(&self, id: &str) -> Result<(), BotError> {
        let Some(mut bot) = self
            .service
            .claim(id, &self.holder, SystemTime::now())
            .await?
        else {
            return Ok(());
        };
        let operation = bot.work.as_ref().ok_or(BotError::Conflict)?.operation;
        let result = async {
            if let Some(target) = bot.work.as_ref().and_then(|work| work.pending_removal.clone()) {
                self.effect(&mut bot, "confirm_removal").await?;
                let outcome = self.provider.retry_removal(&bot, &target).await?;
                self.finish_removal(&mut bot, outcome).await?;
            }
            match operation {
                BotOperation::Create => self.create(&mut bot).await,
                BotOperation::Cleanup | BotOperation::Delete => self.cleanup(&mut bot).await,
                BotOperation::Disable | BotOperation::Enable => self.policy(&mut bot, operation).await,
                BotOperation::Rotate => self.rotate(&mut bot).await,
            }
        }
        .await;
        if let Err(error) = result {
            // A rejected revision fence belongs to another worker. Never issue
            // compensating effects from this stale copy of the aggregate.
            match bot_recovery(
                error == BotError::Conflict,
                bot.work.as_ref().is_some_and(|work| work.effect.is_some()),
                operation == BotOperation::Create,
            ) {
                BotRecovery::Preserve => return Err(error),
                BotRecovery::CleanupCreation {
                    step,
                    defer_seconds,
                } => {
                    self.service.begin_cleanup(&mut bot, &self.holder).await?;
                    // The next claim waits for in-flight dependency deadlines to settle.
                    self.service
                        .defer(&mut bot, &self.holder, step, defer_seconds)
                        .await?;
                }
                BotRecovery::Retry { step } => {
                    self.service.retry(&mut bot, &self.holder, step).await?;
                }
            }
            return Err(error);
        }
        Ok(())
    }
    // formal: no decision — Forward the Bot, holder and step to the durable checkpoint.
    pub(super) async fn step(&self, bot: &mut Bot, step: &str) -> Result<(), BotError> {
        self.service.checkpoint(bot, &self.holder, step).await
    }
    // Proof open — Route reconciliation uses a verified rule. The legacy BotOperation, channel credentials and awaited policy calls still need correspondence.
    async fn policy(&self, bot: &mut Bot, operation: BotOperation) -> Result<(), BotError> {
        self.step(bot, "read_channel").await?;
        let current = self
            .provider
            .channel(bot)
            .await?
            .ok_or(BotError::Unavailable)?;
        if !channel_uses_credentials(&current, &bot.resources.credentials) {
            return Err(BotError::Unavailable);
        }
        let enabled = operation == BotOperation::Enable;
        if reconcile_bot_route(enabled, bot.request.connection_ref.is_some()) {
            // Disabled renewal may have retained a key still used by an old
            // route. Reconcile that route before admitting any new messages.
            // A removed or transferred route leaves this Bot disabled.
            self.effect(bot, "reconcile_route_before_enable").await?;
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
            self.retire_unused_keys(bot, &bot.resources.credentials.clone())
                .await?;
        }
        self.effect(bot, "configure_admission").await?;
        let channel = self
            .provider
            .configure_channel(bot, &current, &bot.resources.credentials, None, enabled)
            .await?;
        if !channel_uses_credentials(&channel, &bot.resources.credentials) {
            return Err(BotError::Unavailable);
        }
        bot.resources.channel = Some(channel.channel);
        self.settled(bot).await?;
        self.service
            .complete(
                bot,
                &self.holder,
                if enabled {
                    BotState::Active
                } else {
                    BotState::Disabled
                },
            )
            .await
    }
}

impl BotWorker {
    pub(super) async fn finish_removal(
        &self,
        bot: &mut Bot,
        outcome: BotRemovalOutcome,
    ) -> Result<(), BotError> {
        let target = match outcome {
            BotRemovalOutcome::Complete => None,
            BotRemovalOutcome::Pending(target) => Some(target),
        };
        let pending = target.is_some();
        self.service
            .record_removal(bot, &self.holder, target)
            .await?;
        if pending {
            return Err(BotError::Unavailable);
        }
        Ok(())
    }

    // formal: no decision — Forward the Bot, holder and step to the durable effect reservation.
    pub(super) async fn effect(&self, bot: &mut Bot, step: &str) -> Result<(), BotError> {
        self.service.reserve_effect(bot, &self.holder, step).await
    }

    // formal: no decision — Forward the settled Bot and holder to the durable service.
    pub(super) async fn settled(&self, bot: &mut Bot) -> Result<(), BotError> {
        self.service.settle_effect(bot, &self.holder).await
    }
}
