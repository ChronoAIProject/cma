//! The fake store's provider mutation permits, decided by the same predicates
//! as the target row's permit admission.
use layer2_core::warm_pool::{PermitAdmission, WarmPoolStatus};

use super::super::ports::MutationRequest;
use super::fake_store::StoreState;

impl StoreState {
    pub(super) fn admit_mutation(&mut self, request: &MutationRequest<'_>) -> PermitAdmission {
        if let Some(meanwhile) = self.before_admit.take() {
            meanwhile(self);
        }
        if let Some(pending) = self.permits.get(request.pool_id) {
            return PermitAdmission::Pending(pending.clone());
        }
        let lease = request.lease;
        let until = request.now_ms.saturating_add(request.margin_ms);
        let admits = self.targets.get(request.pool_id).is_some_and(|record| {
            matches!(
                record.target.status,
                WarmPoolStatus::Preparing | WarmPoolStatus::Active | WarmPoolStatus::Draining
            ) && record.last_op_fence == lease.op_fence
                && record.target.op_lease.as_ref().is_some_and(|held| {
                    held.op_id == lease.op_id
                        && held.op_fence == lease.op_fence
                        && held.owner_member == lease.owner_member
                        && held.lease_until_ms >= until
                })
        });
        if !admits {
            return PermitAdmission::Refused;
        }
        let permit = request.permit.clone();
        self.permits.insert(request.pool_id.to_owned(), permit);
        PermitAdmission::Admitted
    }

    pub(super) fn settle_mutation(&mut self, pool_id: &str, permit_id: &str) -> bool {
        let recorded = self.permits.get(pool_id);
        let matches = recorded.is_some_and(|permit| permit.permit_id == permit_id);
        if matches {
            self.permits.remove(pool_id);
        }
        matches
    }
}
