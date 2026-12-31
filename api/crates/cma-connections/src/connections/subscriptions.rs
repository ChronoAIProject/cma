use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};

use layer2_core::{trigger_domain::BrokerHandoffState, SubjectId};
use layer3_adapter::ingress_budget::{AdmittedError, IngressOwnershipPolicy, SharedOwned};
use tokio::sync::{oneshot, Semaphore};

use cma_auth::SecretValue;

use super::{
    native_codex::{DeviceLogin, NativeCodex, LOGIN_TIMEOUT},
    subscription_store::{
        checked_subscription_record, overflow_subscription_revision, PendingLogin,
        SubscriptionOperation, SubscriptionRecord, SubscriptionStore,
    },
    subscription_tokens::SubscriptionTokens,
    SubscriptionError,
};
use crate::rules::SubscriptionWrite;

#[path = "subscriptions_refresh.rs"]
pub(super) mod refresh;

const HEARTBEAT: Duration = Duration::from_secs(15);
const REFRESH_LEASE: Duration = Duration::from_secs(30);
const REFRESH_BUDGET: Duration = Duration::from_secs(8);
const _: () = assert!(BrokerHandoffState::Pending as u8 == crate::rules::PENDING_LOGIN_TAG);
const _: () = assert!(BrokerHandoffState::Expired as u8 == crate::rules::EXPIRED_LOGIN_TAG);

pub(super) struct NativeLogin {
    device: DeviceLogin,
    completion: oneshot::Receiver<Result<SecretValue, SubscriptionError>>,
    // Dropping the sender also cancels an attempt which failed to become durable.
    cancel: Option<oneshot::Sender<()>>,
}

#[async_trait::async_trait]
pub(super) trait NativeSubscriptionAuth: Send + Sync {
    /// The producer admits process, pipe, cache and cleanup storage before use.
    /// The returned cache must retain this policy through its final physical free.
    // formal: no decision — The trait default always refuses unsupported admitted refresh.
    fn refresh_admitted<'a>(
        &'a self,
        _cache: &'a SharedOwned<SecretValue>,
        _policy: &IngressOwnershipPolicy,
    ) -> Result<SubscriptionOperation<'a, SharedOwned<SecretValue>>, AdmittedError> {
        Err(AdmittedError::Unsupported(
            "admitted native subscription refresh",
        ))
    }

    async fn start(&self) -> Result<NativeLogin, SubscriptionError>;
    async fn refresh(&self, cache: &SecretValue) -> Result<SecretValue, SubscriptionError>;
}

struct PinnedNativeAuth {
    binary: PathBuf,
}

#[async_trait::async_trait]
impl NativeSubscriptionAuth for PinnedNativeAuth {
    // formal: core — Start the exact accepted native login and send its original completion or cancellation. | rules::native_completion
    async fn start(&self) -> Result<NativeLogin, SubscriptionError> {
        let mut native = NativeCodex::open(&self.binary, None).await?;
        let device = native.login().await?;
        let (done, completion) = oneshot::channel();
        let (cancel, cancelled) = oneshot::channel();
        let awaited = device.clone();
        tokio::spawn(async move {
            let outcome = tokio::select! {
                outcome = native.wait_login(&awaited) => outcome,
                _ = cancelled => {
                    let _ = native.cancel(&awaited.login_id).await;
                    Err(SubscriptionError::Cancelled)
                }
            };
            let _ = done.send(outcome);
        });
        Ok(NativeLogin {
            device,
            completion,
            cancel: Some(cancel),
        })
    }

    // formal: core — Send the exact current cache to the pinned process and return the accepted refresh result. | rules::native_account_type
    async fn refresh(&self, cache: &SecretValue) -> Result<SecretValue, SubscriptionError> {
        let mut native = NativeCodex::open(&self.binary, Some(cache)).await?;
        native.refresh().await
    }
}

pub struct CodexSubscriptions {
    store: Arc<dyn SubscriptionStore>,
    native: Arc<dyn NativeSubscriptionAuth>,
    worker: String,
    login_capacity: Arc<Semaphore>,
}

impl CodexSubscriptions {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "admitted source qualification pending")
    )]
    // formal: core — Forward the original inputs to the admitted refresh and its checked result. | rules::preserve_refresh_result
    pub(crate) fn tokens_admitted<'a>(
        &'a self,
        owner: &'a SharedOwned<SubjectId>,
        force: bool,
        previous_account: Option<&'a SharedOwned<String>>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SubscriptionOperation<'a, SharedOwned<SubscriptionTokens>>, AdmittedError> {
        refresh::admitted::tokens(self, owner, force, previous_account, policy)
    }

    // formal: no decision — Construct the manager with the pinned native binary, store, worker identity and capacity.
    pub fn new(store: Arc<dyn SubscriptionStore>) -> Arc<Self> {
        Arc::new(Self {
            store,
            native: Arc::new(PinnedNativeAuth {
                binary: PathBuf::from("/usr/local/bin/codex-native"),
            }),
            worker: uuid::Uuid::new_v4().to_string(),
            login_capacity: Arc::new(Semaphore::new(32)),
        })
    }

    // formal: blocked — NativeSubscriptionAuth, SubscriptionStore, SystemTime and Tokio spawn are effect boundaries. subscription_intent, login_replay, build_login_record and login_start_cas preserve the admitted intent and start a worker only after an acknowledged write. | connections::subscriptions::tests::concurrent_login_replays_the_committed_device_without_starting_its_own_worker
    pub async fn start(
        self: &Arc<Self>,
        owner: &SubjectId,
        intent: &str,
    ) -> Result<PendingLogin, SubscriptionError> {
        if !crate::rules::subscription_intent(intent) {
            return Err(SubscriptionError::Changed);
        }
        let initial = self.get_or_create(owner).await?;
        if let Some(pending) = initial.replay(intent) {
            return Ok(pending.clone());
        }
        let permit = self
            .login_capacity
            .clone()
            .try_acquire_owned()
            .map_err(|_| SubscriptionError::Unavailable)?;
        let native = self.native.start().await?;
        let now = SystemTime::now();
        let pending = PendingLogin {
            intent: intent.to_owned(),
            device: native.device.clone(),
            expires_at: now + LOGIN_TIMEOUT,
            heartbeat_at: now,
            worker: self.worker.clone(),
            state: BrokerHandoffState::Pending,
        };
        let mut current = initial;
        let mut remaining = crate::rules::subscription_cas_budget();
        while crate::rules::take_subscription_attempt(&mut remaining) {
            if let Some(winner) = current.replay(intent) {
                return Ok(winner.clone());
            }
            let next = crate::rules::build_login_record(
                current.clone(),
                pending.clone(),
                overflow_subscription_revision,
            );
            use crate::rules::LoginStartCas;
            match crate::rules::login_start_cas(self.store.replace(&current, next).await)? {
                LoginStartCas::ReadWinner => current = self.record(owner).await?,
                LoginStartCas::StartWorker => {
                    let manager = self.clone();
                    let owner = owner.clone();
                    let enrolled = pending.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        manager.await_login(owner, enrolled, native).await;
                    });
                    return Ok(pending);
                }
            }
        }
        Err(SubscriptionError::Changed)
    }

    // formal: blocked — SubscriptionStore supplies the record. SystemTime supplies the single clock reading, deadline and optional heartbeat age classified by is_pending_login_tag and observe_timed_login. | subscription_status_and_cancel_keep_terminal_and_foreign_intents
    pub async fn status(
        &self,
        owner: &SubjectId,
        intent: &str,
    ) -> Result<PendingLogin, SubscriptionError> {
        let record = self.record(owner).await?;
        let mut login = record
            .pending
            .filter(|login| crate::rules::same_login(&login.intent, intent))
            .ok_or(SubscriptionError::Changed)?;
        let state = login.state as u8;
        if !crate::rules::is_pending_login_tag(state) {
            return Ok(login);
        }
        let now = SystemTime::now();
        let heartbeat_nanos = now
            .duration_since(login.heartbeat_at)
            .ok()
            .map(|age| age.as_nanos());
        use crate::rules::PendingState;
        match crate::rules::observe_timed_login(
            state,
            observed_clock_nanos(now),
            observed_clock_nanos(login.expires_at),
            heartbeat_nanos,
        ) {
            PendingState::Keep => {}
            PendingState::Expired => login.state = BrokerHandoffState::Expired,
            PendingState::Failed => login.state = BrokerHandoffState::Failed,
        }
        Ok(login)
    }

    // formal: no decision — Request the cancellation transition for the supplied owner and intent.
    pub async fn cancel(&self, owner: &SubjectId, intent: &str) -> Result<(), SubscriptionError> {
        self.update_login(
            owner,
            intent,
            None,
            Some(BrokerHandoffState::Cancelled),
            SystemTime::now,
        )
        .await
    }

    // formal: core — Retain the original enrolled owner and intent and apply the checked completion, expiry and cancellation rules before publication. | rules::native_login_failure
    async fn await_login(&self, owner: SubjectId, pending: PendingLogin, mut native: NativeLogin) {
        let mut heartbeat = tokio::time::interval(HEARTBEAT);
        heartbeat.tick().await;
        let outcome = loop {
            tokio::select! {
                completed = &mut native.completion => break completed.unwrap_or(Err(SubscriptionError::Unavailable)),
                _ = heartbeat.tick() => {
                    if self.update_login(&owner, &pending.intent, None, None, SystemTime::now).await.is_err() {
                        if let Some(cancel) = native.cancel.take() { let _ = cancel.send(()); }
                        return;
                    }
                }
            }
        };
        use crate::rules::LoginFailure;
        let observed = match outcome {
            Ok(cache) => {
                let usable = SubscriptionTokens::from_native_cache(&cache)
                    .is_ok_and(|tokens| tokens.usable_at(SystemTime::now()));
                Ok((cache, usable))
            }
            Err(error) => Err(crate::rules::native_login_failure(error)),
        };
        let (cache, state) = match crate::rules::completed_login(observed) {
            Ok(cache) => (Some(cache), BrokerHandoffState::Satisfied),
            Err(LoginFailure::Expired) => (None, BrokerHandoffState::Expired),
            Err(LoginFailure::Cancelled) => (None, BrokerHandoffState::Cancelled),
            Err(LoginFailure::Failed) => (None, BrokerHandoffState::Failed),
        };
        if self
            .update_login(&owner, &pending.intent, cache, Some(state), SystemTime::now)
            .await
            .is_err()
        {
            tracing::warn!("Codex sign-in completion could not be published; retry sign-in if the connection expires");
        }
    }

    // formal: core — Apply the precise pending-owner, expiry, revision and bounded CAS rules to the original store record. | rules::login_write_expired
    async fn update_login(
        &self,
        owner: &SubjectId,
        intent: &str,
        cache: Option<SecretValue>,
        state: Option<BrokerHandoffState>,
        mut clock: impl FnMut() -> SystemTime,
    ) -> Result<(), SubscriptionError> {
        let mut remaining = crate::rules::subscription_cas_budget();
        while crate::rules::take_subscription_attempt(&mut remaining) {
            let current = self.record(owner).await?;
            let next = current.clone();
            let login = next
                .pending
                .as_ref()
                .filter(|login| {
                    crate::rules::owns_pending(
                        crate::rules::same_login(&login.intent, intent),
                        crate::rules::is_pending_login_tag(login.state as u8),
                    )
                })
                .ok_or(SubscriptionError::Changed)?;
            if crate::rules::login_write_expired(
                observed_clock_nanos(clock()),
                observed_clock_nanos(login.expires_at),
                state.map(|state| state as u8),
            ) {
                return Err(SubscriptionError::Expired);
            }
            let next = crate::rules::build_login_update(
                next,
                clock(),
                state,
                cache.clone(),
                overflow_subscription_revision,
            )
            .ok_or(SubscriptionError::Changed)?;
            match crate::rules::subscription_write(self.store.replace(&current, next).await)? {
                SubscriptionWrite::Committed => return Ok(()),
                SubscriptionWrite::Reread => continue,
            }
        }
        Err(SubscriptionError::Changed)
    }

    // formal: core — Preserve the engine's original tokens or domain error and map elapsed timeout to Unavailable. | rules::subscription_refresh_timeout
    pub async fn tokens(
        &self,
        owner: &SubjectId,
        force: bool,
        previous_account: Option<&str>,
    ) -> Result<SubscriptionTokens, SubscriptionError> {
        let observed = tokio::time::timeout(
            REFRESH_BUDGET,
            self.tokens_within(owner, force, previous_account),
        )
        .await;
        crate::rules::subscription_refresh_timeout(observed.ok())
    }

    // formal: no decision — Forward the original owner, force request and prior account to the engine.
    async fn tokens_within(
        &self,
        owner: &SubjectId,
        force: bool,
        previous_account: Option<&str>,
    ) -> Result<SubscriptionTokens, SubscriptionError> {
        refresh::tokens_within(&refresh::Legacy(self), owner, force, previous_account).await
    }

    // formal: core — Select read or insert from the owner-indexed store response and honor the insert acknowledgement before returning the original record. | rules::initial_subscription_read
    async fn get_or_create(
        &self,
        owner: &SubjectId,
    ) -> Result<SubscriptionRecord, SubscriptionError> {
        use crate::rules::InitialSubscriptionRead;
        match crate::rules::initial_subscription_read(self.store.get(owner).await)? {
            InitialSubscriptionRead::Existing(record) => return Ok(record),
            InitialSubscriptionRead::Insert => {}
        }
        let empty = SubscriptionRecord::empty(owner.clone());
        match crate::rules::subscription_write(self.store.insert(empty.clone()).await)? {
            SubscriptionWrite::Committed => Ok(empty),
            SubscriptionWrite::Reread => self.record(owner).await,
        }
    }

    // formal: core — Check the original store payload against the exact requested owner. | rules::subscription_record_owner
    async fn record(&self, owner: &SubjectId) -> Result<SubscriptionRecord, SubscriptionError> {
        checked_subscription_record(self.store.get(owner).await, owner)
    }
}

// formal: blocked — SystemTime::duration_since exposes the platform clock offset. login_clock_nanos represents that offset as an exact signed instant. | subscription_status_and_cancel_keep_terminal_and_foreign_intents
pub(super) fn observed_clock_nanos(time: SystemTime) -> i128 {
    let (before_epoch, offset) = match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(offset) => (false, offset),
        Err(error) => (true, error.duration()),
    };
    crate::rules::login_clock_nanos(before_epoch, offset.as_secs(), offset.subsec_nanos())
}

#[cfg(test)]
#[path = "subscriptions_tests.rs"]
mod tests;
