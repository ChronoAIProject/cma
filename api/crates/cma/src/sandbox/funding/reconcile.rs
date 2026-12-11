//! Refresh provider standing and deliver its runtime-fenced intent through C6.
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use futures_util::{stream, StreamExt};
use layer2_core::{
    sandbox::{
        financial_admission::{
            hold::{FundingControl, HoldIntent, HoldResult, HoldStanding},
            RestrictionReason,
        },
        store::SandboxStore,
    },
    SandboxId, SubjectId,
};
use mongodb::Collection;
use tokio::sync::Mutex;

use super::{
    financial_authority::{self, FinancialAuthority},
    standing_wire::{Observation, Reason, StandingError},
    FundingError, Sandbox, SandboxFundingAdapter,
};

mod intent;
use intent::{ObservationRef, Record};

const PAGE: u32 = 64;
const IO: Duration = Duration::from_secs(2);

pub(super) struct StandingReconciler {
    legacy: Arc<dyn SandboxFundingAdapter>,
    authority: Arc<FinancialAuthority>,
    control: Option<Arc<dyn FundingControl>>,
    after: Mutex<Option<String>>,
}

impl StandingReconciler {
    pub(super) fn new(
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
        let mut targets = BTreeMap::<SubjectId, Vec<SandboxId>>::new();
        for (id, owner) in rows {
            targets.entry(owner).or_default().push(SandboxId(id));
        }
        let mut reads = stream::iter(targets.into_iter().map(|(owner, sandboxes)| async move {
            let observation = tokio::time::timeout(IO, self.authority.refresh_if_due(&owner))
                .await
                .map_err(|_| standing_failure(StandingError::Unavailable))?
                .map_err(standing_failure)?;
            Ok::<_, FundingError>((sandboxes, observation))
        }))
        .buffer_unordered(16);
        let mut refreshed = 0;
        while let Some(read) = reads.next().await {
            match read {
                Ok((sandboxes, Some(observation))) => {
                    refreshed += 1;
                    if self.control.is_some() {
                        for id in sandboxes {
                            if let Err(error) = self.stage(&id, &observation, now).await {
                                tracing::warn!(%error, "Sandbox financial intent could not be staged");
                            }
                        }
                    }
                }
                Ok((_, None)) => {}
                Err(error) => tracing::warn!(%error, "Sandbox standing observation unavailable"),
            }
        }
        Ok(refreshed)
    }

    async fn stage(
        &self,
        id: &SandboxId,
        observation: &Observation,
        now: i64,
    ) -> Result<(), FundingError> {
        if observation.expires <= Instant::now() {
            return Err(FundingError::Conflict);
        }
        let Some(sandbox) = self
            .authority
            .store
            .get_sandbox(id)
            .await
            .map_err(store_failure)?
        else {
            return Ok(());
        };
        let standing = &observation.standing;
        let owner = SubjectId::new(&standing.owner_ref.subject);
        let restriction = match standing.reason_code {
            Reason::BufferExceeded => Some(RestrictionReason::BufferExceeded),
            Reason::ServiceLimit => Some(RestrictionReason::ServiceLimit),
            Reason::AccountSuspended => Some(RestrictionReason::AccountSuspended),
            Reason::Ok | Reason::WithinNegativeBuffer => None,
        };
        let Some(current) = HoldIntent::for_observation(
            &sandbox,
            &HoldStanding {
                owner: &owner,
                account_ref: &standing.account_ref,
                standing_revision: standing.standing_revision.0,
                policy_version: &standing.policy_version,
                valid_until_ms: standing.valid_until_ms.0,
                restriction,
            },
        ) else {
            return Ok(());
        };
        let reference = ObservationRef {
            account_record_id: financial_authority::identity(&standing.owner_ref),
            observed_at_ms: standing.observed_at_ms,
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
        let Some(payload) = row.due(now_ms, now)? else {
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
        let result = if current
            && sandbox
                .as_ref()
                .is_some_and(|sandbox| payload.matches_runtime(sandbox, &row.current, clock))
        {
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
