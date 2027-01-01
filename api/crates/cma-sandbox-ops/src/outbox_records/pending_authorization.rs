//! Bind pending compensation debt authorization to the original BSON row.
use super::debt_transaction::require_lease;
use super::home_state::{DispatchedHome, HomeReleaseTarget};
use super::settlement::reference_resource;
use super::PendingIntent;
use crate::outbox_pending_authorization::{
    authorize_pending as check_pending, PendingAuthorizationPort,
};
use crate::outbox_pending_authorization_rules::{
    PendingDebtIntent, PendingHomeOrigin, PendingHomeRelease,
};
use crate::outbox_shared_values::DebtResource;
use bson::Document;
use cma_core_store::outbox_debt_storage::WriterError;

/// The persisted dispatch fields that the application's allocation owner uses.
#[derive(Clone, Copy)]
pub struct HomeDispatchMarks {
    pub dispatch: &'static str,
    pub single_origin: &'static str,
    pub single_send: fn(Document) -> Document,
}

// formal: no decision — Project the original resource and debt variant for Sandbox Ops.
pub fn authorize_pending(
    row: &Document,
    resource: &DebtResource,
    intent: &PendingIntent,
    marks: HomeDispatchMarks,
) -> Result<(), WriterError> {
    let kind = match intent {
        PendingIntent::CredentialRevoke(_) => PendingDebtIntent::Credential,
        PendingIntent::ChannelUnbind(_) => PendingDebtIntent::Channel,
        PendingIntent::HomeStorageRelease(_) => PendingDebtIntent::Home,
        PendingIntent::HomeReservationRelease(_) => PendingDebtIntent::HomeReservation,
        PendingIntent::HomeReleaseGroup(_) => PendingDebtIntent::HomeGroup,
    };
    check_pending(
        &PendingRow { row, intent, marks },
        reference_resource(resource),
        kind,
    )
}

struct PendingRow<'a> {
    row: &'a Document,
    intent: &'a PendingIntent,
    marks: HomeDispatchMarks,
}

impl PendingAuthorizationPort for PendingRow<'_> {
    type Error = WriterError;
    type Dispatch = DispatchedHome;

    // formal: no decision — Read the original status without introducing a new parse error.
    fn status(&self) -> Option<&str> {
        self.row.get_str("status").ok()
    }

    // formal: no decision — Use the original lease validator and its original error order.
    fn require_lease(
        &self,
        statuses: &[&str],
        operations: &[&str],
        phase: &str,
    ) -> Result<(), WriterError> {
        require_lease(self.row, statuses, operations, phase)
    }

    // formal: no decision — Preserve the order, target count and exact dispatched payloads.
    fn grouped_targets(&self) -> Vec<Option<&DispatchedHome>> {
        let PendingIntent::HomeReleaseGroup(targets) = self.intent else {
            return Vec::new();
        };
        targets
            .iter()
            .map(|target| match target {
                HomeReleaseTarget::Dispatched(target) => Some(target.as_ref()),
                HomeReleaseTarget::Confirmed(_) | HomeReleaseTarget::Reservation(_) => None,
            })
            .collect()
    }

    // formal: no decision — Borrow the actual dispatch Sandbox, operation and accepted fence.
    fn home_origin<'a>(&self, target: &'a DispatchedHome) -> PendingHomeOrigin<'a> {
        PendingHomeOrigin {
            sandbox: &target.request.sandbox_id,
            operation: &target.operation_id,
            fence: target.origin_fence,
        }
    }

    // formal: no decision — Use the original signed allocation marker and single-post formatter.
    fn original_marker(&self, target: &DispatchedHome) -> Result<Document, WriterError> {
        Ok((self.marks.single_send)(target.marker()?))
    }

    // formal: no decision — Read the original release document and exact BSON field types.
    fn release(&self) -> Result<PendingHomeRelease<'_>, WriterError> {
        let release = self
            .row
            .get_document("owner_slot_release_origin")
            .map_err(|_| WriterError::Superseded)?;
        Ok(PendingHomeRelease {
            operation: release.get_str("op_id").ok(),
            fence: release.get_i64("op_fence").ok(),
        })
    }

    // formal: no decision — Borrow both original observed dispatch documents.
    fn stored_markers(&self) -> [Option<&Document>; 2] {
        [
            self.row.get_document(self.marks.dispatch).ok(),
            self.row.get_document(self.marks.single_origin).ok(),
        ]
    }

    // formal: no decision — Read the original rollback cause.
    fn revive_cause(&self) -> Option<&str> {
        self.row.get_str("op_rollback_cause").ok()
    }

    // formal: no decision — Read the original rollback digest string.
    fn revive_digest(&self) -> Option<&str> {
        self.row.get_str("op_revive_rollback_sha256").ok()
    }

    // formal: no decision — Return the existing failed authority error.
    fn superseded(&self) -> WriterError {
        WriterError::Superseded
    }

    // formal: no decision — Return the existing unsupported resource/intent error.
    fn invalid_kind(&self) -> WriterError {
        WriterError::Invalid("debt kind for origin resource")
    }
}
