use super::identity::{barrier_identity, frozen_identity};
use super::{phase, Progress, RevocationWorker, PARTICIPANT_CONCURRENCY};
use crate::revocation_rules::{
    member_evidence, retained_barrier, revocation_capture, revocation_finalized, revocation_finish,
    revocation_member, revocation_page, MemberEvidence, RevocationCapture,
};
use futures_util::{stream, StreamExt};
use layer2_core::resource_access::execution::resource_execution_wire as wire;
use layer2_core::resource_access::execution::{
    unix_millis_now, ExecutionRecordV1, MemberCompletionV1, RevocationOperationV1,
};
use layer2_core::resource_access::execution::{ExecutionError, ExecutionResult, MAX_PAGE_MEMBERS};
use std::time::Duration;

// A control observation deadline supplies no stop evidence. The next turn
// queries the same receiver/request if a reply or commit was lost.
const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(2);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const FINALIZATION_TIMEOUT: Duration = Duration::from_secs(2);

impl RevocationWorker {
    // formal: core — Finalize only after the whole frozen cohort succeeds. Require the same identity in the effective readback. | crate::revocation_rules::revocation_finish, crate::revocation_rules::revocation_finalized
    pub async fn reconcile(&self, id: &wire::Digest) -> ExecutionResult<Progress> {
        let (operation, members) = tokio::time::timeout(CAPTURE_TIMEOUT, self.capture(id))
            .await
            .unwrap_or(Err(ExecutionError::Unavailable))?;
        let Some(members) = members else {
            return Ok(Progress::Effective);
        };
        let mut pending = stream::iter(members.into_iter().map(|member| async {
            // Queueing for local capacity consumes no receiver observation time.
            // The permit covers both control calls and retained evidence writes.
            let _slot = self
                .participant_slots
                .acquire()
                .await
                .map_err(|_| ExecutionError::Unavailable)?;
            tokio::time::timeout(
                OBSERVATION_TIMEOUT,
                self.complete_member(&operation, member),
            )
            .await
            .unwrap_or(Err(ExecutionError::Unknown))
        }))
        .buffer_unordered(PARTICIPANT_CONCURRENCY);
        let mut outcomes = Vec::new();
        while let Some(result) = pending.next().await {
            outcomes.push(result);
        }
        if revocation_finish(operation.frozen_members as usize, &outcomes) {
            // R1 rechecks all frozen rows and lineage in the final transaction.
            // A dropped commit observation may already have committed. The next
            // attempt must reread this operation before doing participant work.
            let finalized =
                tokio::time::timeout(FINALIZATION_TIMEOUT, self.store.finish_revocation(id))
                    .await
                    .unwrap_or(Err(ExecutionError::Unknown))?;
            finalized.validate()?;
            if !revocation_finalized(
                &frozen_identity(&operation)?,
                &frozen_identity(&finalized)?,
                phase(&finalized.phase),
            ) {
                return Err(ExecutionError::EvidenceMismatch);
            }
            return Ok(Progress::Effective);
        }
        let mut completed = 0;
        let mut failures = Vec::new();
        for result in outcomes {
            match result {
                Ok(()) => completed += 1,
                Err(error) => failures.push(error),
            }
        }
        Ok(Progress::Pending {
            completed,
            total: operation.frozen_members,
            deadline_exceeded: operation.deadline_exceeded_at(unix_millis_now()?)?,
            failures,
        })
    }

    // formal: core — Check the requested operation before reaching the pending cohort read. | crate::revocation_rules::revocation_capture
    async fn capture(
        &self,
        id: &wire::Digest,
    ) -> ExecutionResult<(RevocationOperationV1, Option<Vec<ExecutionRecordV1>>)> {
        let operation = self
            .store
            .revocation(id)
            .await?
            .ok_or(ExecutionError::Corrupt)?;
        operation.validate()?;
        let members = match revocation_capture(
            id.as_str(),
            operation.key.operation_id.as_str(),
            phase(&operation.phase),
        ) {
            RevocationCapture::WrongOperation => return Err(ExecutionError::EvidenceMismatch),
            RevocationCapture::AlreadyEffective => None,
            RevocationCapture::ReadMembers => Some(self.cohort(&operation).await?),
        };
        Ok((operation, members))
    }

    // formal: core — Capture every bounded page and the exact next ordinal in the frozen epoch before participant calls. | crate::revocation_rules::revocation_member
    async fn cohort(
        &self,
        operation: &RevocationOperationV1,
    ) -> ExecutionResult<Vec<ExecutionRecordV1>> {
        let mut members = Vec::with_capacity(operation.frozen_members as usize);
        let mut after = 0;
        while after < operation.frozen_members {
            let page = self
                .store
                .frozen_members(&operation.key.operation_id, after, MAX_PAGE_MEMBERS)
                .await?;
            if !revocation_page(MAX_PAGE_MEMBERS, page.len(), true) {
                return Err(ExecutionError::Corrupt);
            }
            for member in page {
                if !revocation_member(
                    after,
                    member.ordinal,
                    operation.frozen_members,
                    operation.epoch.get(),
                    member.epoch.get(),
                ) {
                    return Err(ExecutionError::EvidenceMismatch);
                }
                member.barrier_request(operation)?;
                after = member.ordinal;
                members.push(member);
            }
        }
        Ok(members)
    }

    // formal: core — Qualify retained completion evidence or query the original participant before any new writes. | crate::revocation_rules::member_evidence
    async fn complete_member(
        &self,
        operation: &RevocationOperationV1,
        mut member: ExecutionRecordV1,
    ) -> ExecutionResult<()> {
        let request = member.barrier_request(operation)?;
        match member_evidence(member.completion.is_some(), member.barrier.as_ref()) {
            MemberEvidence::ValidateRetained(barrier) => {
                barrier.validate_for(&request)?;
                return Ok(());
            }
            MemberEvidence::MissingBarrier => return Err(ExecutionError::EvidenceMismatch),
            MemberEvidence::QueryParticipant => {}
        }
        let participant = self.participants.resolve(&member.member).await?;
        participant.require_member(&member.member)?;
        let completion = match participant.receipt(&request).await? {
            Some(receipt) => receipt,
            None => {
                let barrier = participant.barrier(&request).await?;
                member.observe_barrier(&request, &barrier)?;
                self.store.observe_barrier(&barrier).await?;
                participant.stop(&request).await?
            }
        };
        let barrier = match &completion {
            MemberCompletionV1::Execution { receipt } => &receipt.barrier,
            MemberCompletionV1::Release { receipt } => &receipt.barrier,
        };
        let original_barrier = member.barrier.as_ref().map(barrier_identity);
        let barrier_persisted =
            retained_barrier(original_barrier.as_ref(), &barrier_identity(barrier));
        member.observe_barrier(&request, barrier)?;
        member.observe_completion(&completion)?;
        if !barrier_persisted {
            self.store.observe_barrier(barrier).await?;
        }
        self.store.observe_completion(&completion).await
    }
}
