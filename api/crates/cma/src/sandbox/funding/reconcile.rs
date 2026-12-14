//! Refresh provider standing and deliver its runtime-fenced intent through C6.
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, SystemTime},
};

use futures_util::{stream, StreamExt};
use layer2_core::{
    sandbox::{
        financial_admission::hold::{FundingControl, HoldResult},
        financial_admission::{FinancialAdmissionError, FinancialPayer, SpendingAction},
        store::SandboxStore,
        Sandbox,
    },
    SandboxId,
};
use mongodb::Collection;
use tokio::sync::Mutex;

use super::{
    financial_authority::{FinancialAuthority, Retained},
    standing_wire::{OwnerRef, StandingError},
    FundingError, SandboxFundingAdapter,
};

#[cfg(test)]
mod delivery_tests;
mod intent;
use intent::{ObservationRef, Record};

const PAGE: u32 = 64;
const IO: Duration = Duration::from_secs(2);

pub(in crate::sandbox) struct StandingReconciler {
    legacy: Arc<dyn SandboxFundingAdapter>,
    authority: Arc<FinancialAuthority>,
    control: Option<Arc<dyn FundingControl>>,
    after: Mutex<Option<String>>,
}

impl StandingReconciler {
    pub(in crate::sandbox) fn new(
        legacy: Arc<dyn SandboxFundingAdapter>,
        authority: Arc<FinancialAuthority>,
        control: Option<Arc<dyn FundingControl>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            legacy,
            authority,
            control,
            after: Mutex::new(None),
        })
    }

    fn records(&self) -> Collection<Record> {
        self.authority
            .store
            .sandbox_standing_records()
            .clone_with_type()
    }

    async fn refresh(&self, now: i64) -> Result<usize, FundingError> {
        let mut after = self.after.lock().await;
        let rows = self
            .authority
            .store
            .sandbox_standing_owner_page(after.as_deref(), PAGE, self.control.is_some())
            .await
            .map_err(store_failure)?;
        *after = if rows.len() == PAGE as usize {
            rows.last().map(|(id, _)| id.clone())
        } else {
            None
        };
        drop(after);
        let mut owners = stream::iter(rows.into_iter().map(|(id, owner)| async move {
            let id = SandboxId(id);
            let target = tokio::time::timeout(IO, self.authority.sandbox_owner(&id, &owner))
                .await
                .map_err(|_| StandingError::Unavailable)??;
            Ok::<_, StandingError>((id, target))
        }))
        .buffer_unordered(16);
        let mut targets = BTreeMap::<OwnerRef, Vec<SandboxId>>::new();
        while let Some(owner) = owners.next().await {
            match owner {
                Ok((id, Some(owner))) => targets.entry(owner).or_default().push(id),
                Ok((_, None)) => {}
                Err(error) => tracing::warn!(%error, "Sandbox standing owner is unavailable"),
            }
        }
        let mut reads = stream::iter(targets.into_iter().map(|(owner, sandboxes)| async move {
            let (refreshed, observation) = tokio::time::timeout(
                IO,
                self.authority
                    .refresh_if_due(&owner, self.control.is_some()),
            )
            .await
            .map_err(|_| standing_failure(StandingError::Unavailable))?
            .map_err(standing_failure)?;
            Ok::<_, FundingError>((sandboxes, refreshed, observation))
        }))
        .buffer_unordered(16);
        let mut refreshed = 0;
        while let Some(read) = reads.next().await {
            match read {
                Ok((sandboxes, read_provider, observation)) => {
                    refreshed += usize::from(read_provider);
                    if let Some(observation) = observation {
                        for id in sandboxes {
                            if let Err(error) = self.stage(&id, &observation, now).await {
                                tracing::warn!(%error, "Sandbox financial intent could not be staged");
                            }
                        }
                    }
                }
                Err(error) => tracing::warn!(%error, "Sandbox standing observation unavailable"),
            }
        }
        Ok(refreshed)
    }

    async fn stage(
        &self,
        id: &SandboxId,
        observation: &Retained,
        now: i64,
    ) -> Result<(), FundingError> {
        let Some(sandbox) = self
            .authority
            .store
            .get_sandbox(id)
            .await
            .map_err(store_failure)?
        else {
            return Ok(());
        };
        let wall = super::standing::wall_ms().map_err(standing_failure)?;
        let Some(current) = observation.hold_for(&sandbox, wall) else {
            return Ok(());
        };
        let reference = ObservationRef {
            account_record_id: observation.id.clone(),
            observed_at_ms: observation.observed_at_ms,
        };
        if !self
            .authority
            .is_current_hold(
                &reference.account_record_id,
                reference.observed_at_ms,
                &current,
            )
            .await
            .map_err(standing_failure)?
        {
            return Err(FundingError::Conflict);
        }
        let records = self.records();
        let candidate = Record::new(current, reference, now)?;
        let mut row = match intent::load(&records, id).await? {
            Some(mut existing) => {
                if !existing.stage(candidate)? {
                    return Ok(());
                }
                existing
            }
            None => candidate,
        };
        if !intent::save(&records, &mut row).await? {
            return Err(FundingError::Conflict);
        }
        Ok(())
    }

    async fn deliver(
        &self,
        control: &dyn FundingControl,
        mut row: Record,
        now_ms: u64,
        now: i64,
    ) -> Result<(), FundingError> {
        let records = self.records();
        row.validate(&row.current.sandbox_id)?;
        let next_retry = row.retry_at;
        let Some(mut payload) = row.due(now_ms, now)? else {
            // A process can disappear after claiming the last attempt and
            // before recording its result. Preserve that row for operators.
            if row.retry_at != next_retry && intent::save(&records, &mut row).await? {
                tracing::error!("Sandbox financial hold delivery exhausted its retry budget");
            }
            return Ok(());
        };
        if !intent::save(&records, &mut row).await? {
            return Ok(());
        }
        let sandbox = self
            .authority
            .store
            .get_sandbox(&row.current.sandbox_id)
            .await
            .map_err(store_failure)?;
        let reference = &row.observation_ref;
        let current = self
            .authority
            .is_current_hold(
                &reference.account_record_id,
                reference.observed_at_ms,
                &row.current,
            )
            .await
            .map_err(standing_failure)?;
        let wall = super::standing::wall_ms().map_err(standing_failure)?;
        let key = payload.delivery_key().ok_or(FundingError::Conflict)?;
        let clock = now_ms.max(wall);
        let matching_runtime = sandbox.filter(|sandbox| {
            if let Some(expiry) = sandbox.lifecycle.financial_hold.as_deref()
                .and_then(|hold| hold.rebase_expiry(sandbox, &payload, clock))
            {
                payload = expiry;
                return true;
            }
            payload.matches_runtime(sandbox, &row.current, clock)
                || layer2_core::sandbox::financial_admission::hold::LifecycleFinancialHold::reconcile(
                    sandbox,
                    payload.clone(),
                    clock,
                ) == Err(HoldResult::AlreadyApplied)
        });
        // The retained reference carries the C4 kind without changing the C6 wire.
        let matching_kind = if let Some(sandbox) = matching_runtime.filter(|_| current) {
            self.authority
                .sandbox_owner(&sandbox.id, &sandbox.owner)
                .await
                .map_err(standing_failure)?
                .is_some_and(|owner| {
                    reference.account_record_id.get_str("kind").ok() == Some(owner.kind.as_str())
                })
        } else {
            false
        };
        let result = if matching_kind {
            tokio::time::timeout(IO, control.reconcile_financial_hold(payload))
                .await
                .unwrap_or(HoldResult::Retryable)
        } else {
            HoldResult::Superseded
        };
        let exhausted = result == HoldResult::Retryable && row.attempts >= intent::MAX_ATTEMPTS;
        row.acknowledge(result);
        if intent::save(&records, &mut row).await? {
            if exhausted {
                tracing::error!(delivery = %key, "Sandbox financial hold delivery exhausted its retry budget");
            } else {
                tracing::debug!(delivery = %key, "Sandbox financial hold delivery checkpointed");
            }
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl SandboxFundingAdapter for StandingReconciler {
    fn checks_current_spending(&self) -> bool {
        self.authority.admission().is_some()
    }

    async fn require_spending(
        &self,
        sandbox: &Sandbox,
        action: SpendingAction,
    ) -> Result<(), FundingError> {
        if let Some(admission) = self.authority.admission() {
            admission
                .require_current(FinancialPayer::for_sandbox(sandbox), action)
                .await
                .map_err(|error| match error {
                    FinancialAdmissionError::Restricted { .. } => {
                        FundingError::Unfunded("Sandbox spending is restricted".into())
                    }
                    FinancialAdmissionError::Unavailable => {
                        FundingError::Retryable("Sandbox financial authority unavailable".into())
                    }
                })?;
        }
        Ok(())
    }

    async fn ensure_coverage(
        &self,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        self.legacy.ensure_coverage(sandbox, now).await
    }

    async fn settle(&self, sandbox: &Sandbox, now: SystemTime) -> Result<(), FundingError> {
        self.legacy.settle(sandbox, now).await
    }

    async fn renew_due(&self, now: SystemTime) -> Result<usize, FundingError> {
        let epoch = now
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| FundingError::Conflict)?;
        let seconds = i64::try_from(epoch.as_secs()).map_err(|_| FundingError::Conflict)?;
        let millis = u64::try_from(epoch.as_millis()).map_err(|_| FundingError::Conflict)?;
        let (legacy, refreshed) = tokio::join!(
            self.legacy.renew_due(now),
            tokio::time::timeout(IO.saturating_mul(5), self.refresh(seconds))
        );
        if let Some(control) = &self.control {
            let due = intent::due(&self.records(), seconds).await?;
            let mut deliveries = stream::iter(due.into_iter().map(|row| async move {
                tokio::time::timeout(
                    IO.saturating_mul(3),
                    self.deliver(control.as_ref(), row, millis, seconds),
                )
                .await
            }))
            .buffer_unordered(16);
            while let Some(result) = deliveries.next().await {
                if let Err(error) = result.unwrap_or_else(|_| {
                    Err(FundingError::Retryable(
                        "Sandbox financial hold delivery timed out".into(),
                    ))
                }) {
                    tracing::warn!(%error, "Sandbox financial hold delivery will retry");
                }
            }
        }
        let refreshed = refreshed
            .map_err(|_| FundingError::Retryable("Sandbox standing sweep timed out".into()))??;
        Ok(legacy? + refreshed)
    }
}

fn store_failure(_: layer2_core::sandbox::store::SandboxStoreError) -> FundingError {
    FundingError::Retryable("Sandbox runtime authority unavailable".into())
}

fn standing_failure(_: StandingError) -> FundingError {
    FundingError::Retryable("Sandbox standing authority unavailable".into())
}
