//! Run admitted Bot work through the execution port.
use layer2_core::{
    bots::{
        Bot, BotChannelObservation, BotCredentialSet, BotError, BotExternal, BotKeyRole,
        BotOperation, BotResources, BotSecrets, BotService, BotState,
    },
    seconds_from_rfc3339, Authorization, Caller, Capability,
};
use std::{sync::Arc, time::SystemTime};

mod creation;
mod rotation;

#[cfg(test)]
mod execution_tests;

pub struct BotWorker {
    pub(super) service: Arc<BotService>,
    pub(super) external: Arc<dyn BotExternal>,
    pub(super) holder: String,
}
impl BotWorker {
    /// A previously admitted Bot renews its own expiring credentials. Adapters
    /// still verify the owner's current authority before each external effect.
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
            if !matches!(bot.state, BotState::Active | BotState::Disabled)
                || bot
                    .resources
                    .credentials
                    .expires_at
                    .as_deref()
                    .and_then(seconds_from_rfc3339)
                    .is_none_or(|expiry| expiry > now.saturating_add(3 * 24 * 60 * 60))
            {
                return Ok(());
            }
            let caller = Caller::new(bot.owner, Authorization::new([Capability::ManageOwnBots]));
            self.service
                .admit(&caller, id, BotOperation::Rotate)
                .await?;
        }
        self.run(id).await
    }
    pub fn new(service: Arc<BotService>, external: Arc<dyn BotExternal>, holder: String) -> Self {
        Self {
            service,
            external,
            holder,
        }
    }
    pub async fn run(&self, id: &str) -> Result<(), BotError> {
        let Some(mut bot) = self
            .service
            .claim(id, &self.holder, SystemTime::now())
            .await?
        else {
            return Ok(());
        };
        let operation = bot.work.as_ref().ok_or(BotError::Conflict)?.operation;
        let result = match operation {
            BotOperation::Create => self.create(&mut bot).await,
            BotOperation::Cleanup | BotOperation::Delete => self.cleanup(&mut bot).await,
            BotOperation::Disable | BotOperation::Enable => self.policy(&mut bot, operation).await,
            BotOperation::Rotate => self.rotate(&mut bot).await,
        };
        if let Err(error) = result {
            // A rejected revision fence belongs to another worker. Never issue
            // compensating effects from this stale copy of the aggregate.
            if error == BotError::Conflict
                || bot.work.as_ref().is_some_and(|work| work.effect.is_some())
            {
                return Err(error);
            }
            if operation == BotOperation::Create {
                self.service.begin_cleanup(&mut bot, &self.holder).await?;
                // Keep admission failures reviewable and cleanup durable. The
                // next claim waits for in-flight dependency deadlines to settle.
                self.service
                    .defer(&mut bot, &self.holder, "cleanup_pending", 120)
                    .await?;
            } else {
                self.service
                    .retry(&mut bot, &self.holder, "dependency_retry")
                    .await?;
            }
            return Err(error);
        }
        Ok(())
    }
    pub(super) async fn step(&self, bot: &mut Bot, step: &str) -> Result<(), BotError> {
        self.service.checkpoint(bot, &self.holder, step).await
    }
    async fn policy(&self, bot: &mut Bot, operation: BotOperation) -> Result<(), BotError> {
        self.step(bot, "read_channel").await?;
        let current = self
            .external
            .channel(bot)
            .await?
            .ok_or(BotError::Unavailable)?;
        if !current.uses(&bot.resources.credentials) {
            return Err(BotError::Unavailable);
        }
        let enabled = operation == BotOperation::Enable;
        if enabled && bot.request.connection_ref.is_none() {
            // Disabled renewal may have retained a key still used by an old
            // route. Reconcile that route before admitting any new messages.
            // A removed or transferred route leaves this Bot disabled.
            self.effect(bot, "reconcile_route_before_enable").await?;
            self.external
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
            .external
            .configure_channel(bot, &current, &bot.resources.credentials, None, enabled)
            .await?;
        if !channel.uses(&bot.resources.credentials) {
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
    pub(super) async fn effect(&self, bot: &mut Bot, step: &str) -> Result<(), BotError> {
        self.service.reserve_effect(bot, &self.holder, step).await
    }

    pub(super) async fn settled(&self, bot: &mut Bot) -> Result<(), BotError> {
        self.service.settle_effect(bot, &self.holder).await
    }
}
