use super::*;
use crate::store::agent_ownership::admission::MemberPermit;
use crate::store::agent_ownership::coalescing::{ChallengeAdmission, ChallengeTrace};
use crate::store::transaction_terminal::{with_member_permit_until_settled, AdmittedTransaction};
use layer2_core::agent_ownership::STORE_DEADLINE_MS;
use std::sync::Arc;
use tokio::time::Instant;

impl MongoAgentOwnership {
    pub(in crate::store::agent_ownership) async fn renew_owner(
        &self,
        token: &OwnershipToken,
        cutoff: Option<Instant>,
    ) -> Result<OwnershipLease, OwnershipError> {
        self.change(Change::Renew(RenewalDiagnostic::new(token)), cutoff, None)
            .await?
            .ok_or(OwnershipError::Stale)
    }

    pub(in crate::store::agent_ownership) async fn renew_owner_for_challenge(
        &self,
        token: &OwnershipToken,
        received_at: Instant,
        deadline: Instant,
    ) -> Result<OwnershipLease, OwnershipError> {
        self.change(
            Change::Renew(RenewalDiagnostic::new(token)),
            Some(deadline),
            Some(received_at),
        )
        .await?
        .ok_or(OwnershipError::Stale)
    }

    pub(in crate::store::agent_ownership) async fn release_owner(
        &self,
        token: &OwnershipToken,
    ) -> Result<(), OwnershipError> {
        self.change(Change::Release(token), None, None)
            .await
            .map(|_| ())
    }

    pub(super) async fn change(
        &self,
        mut change: Change<'_>,
        cutoff: Option<Instant>,
        received_at: Option<Instant>,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut last_conflict = None;
        let started = Instant::now();
        let store_deadline = started + Duration::from_millis(STORE_DEADLINE_MS);
        let deadline = cutoff.map_or(store_deadline, |cutoff| cutoff.min(store_deadline));
        let challenge = change.renewal().and_then(|diagnostic| {
            if self.uses_member_admission(&diagnostic.token().instance_id) {
                diagnostic.observe_admission(started, deadline);
            }
            received_at
                .map(|received_at| ChallengeTrace::new(diagnostic.token(), received_at, deadline))
        });
        let result = tokio::time::timeout_at(
            deadline,
            self.change_with_retry(
                &mut change,
                &mut last_conflict,
                deadline,
                cutoff.is_some(),
                challenge.as_ref(),
            ),
        )
        .await;
        let result = match result {
            Ok(Ok(Some(_)))
                if challenge
                    .as_ref()
                    .is_some_and(|trace| !trace.is_live(Instant::now())) =>
            {
                Ok(Err(unavailable("challenge renewal exceeded its deadline")))
            }
            result => result,
        };
        if let Some(diagnostic) = change.renewal() {
            let outcome = match &result {
                Ok(Ok(Some(_))) => None,
                Ok(Ok(None) | Err(OwnershipError::Stale)) => Some("stale"),
                Ok(Err(OwnershipError::IncompatibleProtocol)) => Some("incompatible_protocol"),
                Ok(Err(OwnershipError::Invalid(_))) => Some("invalid_record"),
                Ok(Err(OwnershipError::Unavailable(_))) => Some("store_unavailable"),
                Err(_) => Some("transaction_deadline"),
            };
            diagnostic.finish(outcome);
        }
        match result {
            Ok(Ok(Some(lease))) => {
                if let Some(trace) = challenge {
                    trace.emit("returned", None);
                }
                Ok(Some(lease))
            }
            Ok(result) => result,
            Err(_) => Err(unavailable(match last_conflict {
                Some(error) => format!(
                    "Agent ownership transaction exceeded its deadline after a known abort: {error}"
                ),
                None => "Agent ownership transaction exceeded its deadline".into(),
            })),
        }
    }

    async fn change_with_retry(
        &self,
        change: &mut Change<'_>,
        last_conflict: &mut Option<String>,
        deadline: Instant,
        enforce_cutoff: bool,
        challenge: Option<&Arc<ChallengeTrace>>,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut delay = Duration::from_millis(5);
        let mut may_share = challenge;
        loop {
            let permit = if let Some(trace) = may_share {
                change.phase("member_admission");
                match self.admit_challenge_renewal(trace, deadline).await? {
                    ChallengeAdmission::Permit(permit) => permit,
                    ChallengeAdmission::Shared(Some(lease)) => return Ok(Some(lease)),
                    ChallengeAdmission::Shared(None) => {
                        may_share = None;
                        continue;
                    }
                }
            } else if let Some(diagnostic) = change.renewal() {
                diagnostic.phase("member_admission");
                self.admit_member_write(&diagnostic.token().instance_id, deadline, "renew")
                    .await
                    .map_err(unavailable)?
            } else {
                None
            };
            change.phase("start_session");
            let mut session = self
                .client
                .start_session()
                .await
                .inspect_err(|error| change.driver_error(error))
                .map_err(unavailable)?;
            if enforce_cutoff && Instant::now() >= deadline {
                return Err(unavailable(
                    "Agent ownership transaction exceeded its deadline",
                ));
            }
            let permit_id = permit.as_ref().and_then(MemberPermit::diagnostic_id);
            if let Some(trace) = challenge {
                trace.emit("singleton_dispatch", permit_id);
            }
            match with_member_permit_until_settled(
                permit.map(|permit| AdmittedTransaction::new(permit, &session)),
                self.change_attempt(change, &mut session),
                |result| {
                    challenge.is_none() || !matches!(result, Err(OwnershipError::Unavailable(_)))
                },
            )
            .await?
            {
                AttemptOutcome::Finished(result) => return Ok(result),
                AttemptOutcome::Retry(error) => {
                    let backoff = Instant::now();
                    wait_after_abort(error, &mut delay, last_conflict).await;
                    if let Some(diagnostic) = change.renewal() {
                        diagnostic.backoff_completed(backoff.elapsed());
                    }
                }
            }
        }
    }
}
