//! Run admitted Bot work through the execution port.
use crate::rules::bot_worker_rules::{
    bot_recovery, bot_renewal_due, reconcile_bot_route, BotRecovery,
};
use crate::rules::bot_workflow::{bot_job_effect, bot_run_start, BotJob, BotRunStart, JobEffect};
use crate::rules::provider_readback::channel_credentials_match;
use layer2_core::{
    bots::{
        Bot, BotChannelObservation, BotCredentialSet, BotError, BotExternal, BotKeyRole,
        BotOperation, BotResources, BotSecrets, BotService, BotState,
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

// formal: no decision — Project each Layer 2 operation to its corresponding workflow tag.
fn project_job(operation: BotOperation) -> BotJob {
    match operation {
        BotOperation::Create => BotJob::Create,
        BotOperation::Disable => BotJob::Disable,
        BotOperation::Enable => BotJob::Enable,
        BotOperation::Rotate => BotJob::Rotate,
        BotOperation::Delete => BotJob::Delete,
        BotOperation::Cleanup => BotJob::Cleanup,
    }
}

pub struct BotWorker {
    pub(super) service: Arc<BotService>,
    pub(super) provider: Arc<dyn BotExternal>,
    pub(super) holder: String,
}
impl BotWorker {
    /// A previously admitted Bot renews its own expiring credentials. Adapters
    /// still verify the owner's current authority before each provider effect.
    // formal: core — Select retained work or the existing expiry check before renewing. | rules::bot_workflow::bot_run_start
    pub async fn run_due(&self, id: &str) -> Result<(), BotError> {
        let bot = self
            .service
            .load_for_worker(id)
            .await?
            .ok_or(BotError::NotFound)?;
        if matches!(
            bot_run_start(bot.work.is_some()),
            BotRunStart::InspectExpiry
        ) {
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
    // formal: core — Dispatch the retained job and apply its verified failure recovery. | rules::bot_workflow::bot_job_effect
    pub async fn run(&self, id: &str) -> Result<(), BotError> {
        let Some(mut bot) = self
            .service
            .claim(id, &self.holder, SystemTime::now())
            .await?
        else {
            return Ok(());
        };
        let job = bot.work.as_ref().map(|work| project_job(work.operation));
        let action = bot_job_effect(job).ok_or(BotError::Conflict)?;
        let creating = matches!(&action, JobEffect::Create);
        let result = match action {
            JobEffect::Create => self.create(&mut bot).await,
            JobEffect::Cleanup => self.cleanup(&mut bot).await,
            JobEffect::Configure { enabled } => self.policy(&mut bot, enabled).await,
            JobEffect::Rotate => self.rotate(&mut bot).await,
        };
        if let Err(error) = result {
            // A rejected revision fence belongs to another worker. Never issue
            // compensating effects from this stale copy of the aggregate.
            match bot_recovery(
                error == BotError::Conflict,
                bot.work.as_ref().is_some_and(|work| work.effect.is_some()),
                creating,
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
    // formal: core — Apply the admitted enable or disable plan and require exact channel readback. | rules::bot_worker_rules::reconcile_bot_route
    async fn policy(&self, bot: &mut Bot, enabled: bool) -> Result<(), BotError> {
        self.step(bot, "read_channel").await?;
        let current = self
            .provider
            .channel(bot)
            .await?
            .ok_or(BotError::Unavailable)?;
        if !channel_uses_credentials(&current, &bot.resources.credentials) {
            return Err(BotError::Unavailable);
        }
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
    // formal: no decision — Forward the Bot, holder and step to the durable effect reservation.
    pub(super) async fn effect(&self, bot: &mut Bot, step: &str) -> Result<(), BotError> {
        self.service.reserve_effect(bot, &self.holder, step).await
    }

    // formal: no decision — Forward the settled Bot and holder to the durable service.
    pub(super) async fn settled(&self, bot: &mut Bot) -> Result<(), BotError> {
        self.service.settle_effect(bot, &self.holder).await
    }
}
