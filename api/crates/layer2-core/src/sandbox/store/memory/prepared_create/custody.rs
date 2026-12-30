//! Numbered Prepared writes use the admitted allocation and current parent lease.

use cma_operation_runner::fenced_timeout::Confirmed;

use super::super::super::create_publication_rules::{
    prepared_claim_epoch, prepared_rollback_marker, PreparedMarker,
};
use super::super::super::pause_authority::{
    advance_expired_pause_lease, install_numbered_claim_lease, lookup_pause_lease,
    matches_pause_marker_claim, PauseLeaseAdvance, PauseLeaseLookup,
};
use super::*;

impl InMemorySandboxStore {
    /// Read the numbered context from the admitted reservation and actual parent.
    // formal: open — Bind the locked row and stored lease to the original parent postimage.
    pub fn numbered_prepared_context(&self, id: &SandboxId) -> Option<OperationContext> {
        let state = self.lock();
        let parent = state.sandboxes.get(id)?;
        let lineage = state.prepared_creates.get(id)?.lineage.as_ref()?;
        let command_retained = lineage.first_command.as_ref().is_none_or(|receipt| {
            state
                .agent_commands
                .get(&receipt.envelope.command_id)
                .is_some_and(|command| &command.receipt == receipt)
        });
        (lineage.matches_parent(parent) && command_retained).then(|| lineage.context.clone())
    }

    /// Advance expired custody without changing the allocation, operation or deadline.
    // formal: open — Use the exact locked predecessor with the existing Domain lease and epoch decisions.
    pub fn claim_expired_prepared(
        &self,
        expected: &OperationContext,
        member: &str,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        let mut state = self.lock();
        let state = &mut *state;
        let id = &expected.sandbox_id;
        let Some(parent) = state.sandboxes.get_mut(id) else {
            return Ok(Confirmed::Superseded);
        };
        let previous = match lookup_pause_lease(&expected.lease, parent.operation_lease()) {
            PauseLeaseLookup::Missing => return Ok(Confirmed::Superseded),
            PauseLeaseLookup::StaleFence => return Ok(Confirmed::StaleFence),
            PauseLeaseLookup::Current(lease) => lease,
        };
        let Some(lineage) = state
            .prepared_creates
            .get_mut(id)
            .and_then(|row| row.lineage.as_mut())
        else {
            return Ok(Confirmed::Superseded);
        };
        if &lineage.context != expected || !lineage.matches_parent(parent) {
            return Ok(Confirmed::Superseded);
        }
        let now = super::super::transactions::store_clock_ms()?;
        let next = match advance_expired_pause_lease(previous, member.to_owned(), now) {
            PauseLeaseAdvance::StillLive => return Ok(Confirmed::Superseded),
            PauseLeaseAdvance::CannotAdvance => return Err(SandboxStoreError::Conflict),
            PauseLeaseAdvance::Install(lease) => lease,
        };
        let epoch = prepared_claim_epoch(&previous.owner_member, member, expected.owner_epoch)
            .ok_or(SandboxStoreError::Conflict)?;
        lineage.context.lease = install_numbered_claim_lease(&mut parent.lifecycle.op_lease, next);
        lineage.context.owner_epoch = epoch;
        Ok(Confirmed::Applied(lineage.context.clone()))
    }

    /// Move the exact live Prepared context into rollback and retain its first cause.
    // formal: open — Confirm the exact numbered parent before applying the proved marker transition.
    pub fn mark_prepared_fencing_rollback(
        &self,
        expected: &OperationContext,
        requested: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let mut state = self.lock();
        let state = &mut *state;
        let id = &expected.sandbox_id;
        let Some(parent) = state.sandboxes.get_mut(id) else {
            return Ok(Confirmed::Superseded);
        };
        let previous = match lookup_pause_lease(&expected.lease, parent.operation_lease()) {
            PauseLeaseLookup::Missing => return Ok(Confirmed::Superseded),
            PauseLeaseLookup::StaleFence => return Ok(Confirmed::StaleFence),
            PauseLeaseLookup::Current(lease) => lease,
        };
        let Some(lineage) = state
            .prepared_creates
            .get_mut(id)
            .and_then(|row| row.lineage.as_mut())
        else {
            return Ok(Confirmed::Superseded);
        };
        if !lineage.matches_parent(parent)
            || !matches_pause_marker_claim(
                lineage.context.receiver_claim(),
                previous,
                expected.receiver_claim(),
            )
        {
            return Ok(Confirmed::Superseded);
        }
        match prepared_rollback_marker(
            previous.phase,
            previous.lease_until_ms,
            previous.deadline_at_ms,
            super::super::transactions::store_clock_ms()?,
            lineage.cause,
            requested,
        ) {
            PreparedMarker::Superseded => Ok(Confirmed::Superseded),
            PreparedMarker::Corrupt => Err(SandboxStoreError::Corrupt(
                "Prepared Create rollback cause disagrees with its phase".into(),
            )),
            PreparedMarker::Replay(cause) => Ok(Confirmed::Replayed(cause)),
            PreparedMarker::Install(cause) => {
                let lease = parent
                    .lifecycle
                    .op_lease
                    .as_mut()
                    .ok_or(SandboxStoreError::Conflict)?;
                lease.phase = OpExecPhase::FencingRollback;
                lineage.context.lease.phase = OpExecPhase::FencingRollback;
                lineage.cause = Some(cause);
                Ok(Confirmed::Applied(cause))
            }
        }
    }
}

impl PreparedLineage {
    // formal: blocked — Compare the opaque admitted parent after restoring only its original numbered lease.
    pub(super) fn matches_parent(&self, parent: &Sandbox) -> bool {
        if parent.in_flight_operation() != Some(&self.context.lease) {
            return false;
        }
        let mut observed = parent.clone();
        observed.hydrate_operation_lease(self.parent.operation_lease().cloned());
        observed == self.parent
    }
}
