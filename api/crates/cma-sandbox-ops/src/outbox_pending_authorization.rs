//! Authorize a pending outbox debt using the original BSON observations.

use mongodb::bson::Document;

use crate::{
    outbox_payable_mint_rules::ReferenceResource,
    outbox_pending_authorization_rules::{
        pending_failed_home, pending_lease, pending_revive_cause, pending_revive_digest,
        pending_sole_dispatch, pending_status_read, PendingDebtIntent, PendingDispatchMarker,
        PendingExtra, PendingHomeOrigin, PendingHomeRelease,
    },
};

pub trait PendingAuthorizationPort {
    type Error;
    type Dispatch;

    fn status(&self) -> Option<&str>;
    fn require_lease(
        &self,
        statuses: &[&str],
        operations: &[&str],
        phase: &str,
    ) -> Result<(), Self::Error>;
    fn grouped_targets(&self) -> Vec<Option<&Self::Dispatch>>;
    fn home_origin<'a>(&self, target: &'a Self::Dispatch) -> PendingHomeOrigin<'a>;
    fn original_marker(&self, target: &Self::Dispatch) -> Result<Document, Self::Error>;
    fn release(&self) -> Result<PendingHomeRelease<'_>, Self::Error>;
    fn stored_markers(&self) -> [Option<&Document>; 2];
    fn revive_cause(&self) -> Option<&str>;
    fn revive_digest(&self) -> Option<&str>;
    fn superseded(&self) -> Self::Error;
    fn invalid_kind(&self) -> Self::Error;
}

// formal: blocked — Read BSON status, lease and rollback evidence in their original order. The pending rules select the lease and bind original rollback evidence. | outbox_pending_authorization::pending_authorization_preserves_lease_and_evidence_order
pub fn authorize_pending<P: PendingAuthorizationPort>(
    port: &P,
    resource: ReferenceResource<'_>,
    intent: PendingDebtIntent,
) -> Result<(), P::Error> {
    let status = if pending_status_read(resource, intent) {
        port.status()
    } else {
        None
    };
    let plan = pending_lease(resource, intent, status).ok_or_else(|| port.invalid_kind())?;
    port.require_lease(plan.statuses, plan.operations, plan.phase)?;
    match plan.extra {
        PendingExtra::None => Ok(()),
        PendingExtra::ReviveRollback => {
            if pending_revive_cause(port.revive_cause())
                && pending_revive_digest(port.revive_digest())
            {
                Ok(())
            } else {
                Err(port.superseded())
            }
        }
        PendingExtra::DispatchedHome(sandbox) => {
            let targets = port.grouped_targets();
            let target = pending_sole_dispatch(&targets).ok_or_else(|| port.superseded())?;
            let marker = port.original_marker(target)?;
            let release = port.release()?;
            let expected = read_pending_marker(&marker);
            let observed = port
                .stored_markers()
                .map(|marker| marker.and_then(read_pending_marker));
            if pending_failed_home(
                sandbox,
                port.home_origin(target),
                release,
                expected,
                observed,
            ) {
                Ok(())
            } else {
                Err(port.superseded())
            }
        }
    }
}

// BSON 3.1.0 derives Document equality over IndexMap, which matches values by key regardless of insertion order.
// formal: blocked — Use the BSON library to project the original marker field types and field count for the exact comparison rule. | outbox_pending_authorization::pending_marker_matches_original_bson_equality
pub fn read_pending_marker(document: &Document) -> Option<PendingDispatchMarker<'_>> {
    Some(PendingDispatchMarker {
        field_count: document.len(),
        operation: document.get_str("op_id").ok()?,
        fence: document.get_i64("origin_fence").ok()?,
        allocation: document.get_str("allocation_id").ok()?,
        generation: document.get_i64("runtime_generation").ok()?,
        digest: document.get_str("request_digest").ok()?,
        single_post: document.get_bool("single_post").ok()?,
    })
}
