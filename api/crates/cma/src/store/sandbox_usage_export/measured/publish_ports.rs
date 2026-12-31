use super::freeze::MeasuredPublication;
use super::{corrupt, record_error, transaction, CaptureStore, ClientSession, MeasuredLease};
use crate::store::sandbox_events::TransactionEventError;
use cma_usage::measured_publication::{self, MeasuredPublicationContext, MeasuredPublicationError};
use layer2_core::sandbox::store::SandboxStoreError;

impl CaptureStore {
    // formal: core — Keep the measured transaction and the original publication closure. | cma_usage::measured_publication_rules::measured_publication_plan
    pub(crate) async fn publish_measured(
        &self,
        lease: &MeasuredLease,
        publication: &MeasuredPublication,
    ) -> Result<bool, SandboxStoreError> {
        transaction::run(
            self,
            (self, lease, publication),
            |&(store, lease, publication), session| {
                Box::pin(store.publish_measured_in(session, lease, publication))
            },
        )
        .await
    }

    // formal: core — Pass the same lease, prepared bytes and session to the Usage publication fence. | cma_usage::measured_publication_rules::measured_publication_same_stream
    pub(super) async fn publish_measured_in(
        &self,
        session: &mut ClientSession,
        lease: &MeasuredLease,
        publication: &MeasuredPublication,
    ) -> Result<bool, TransactionEventError> {
        measured_publication::publish_measured_in(
            self,
            session,
            lease,
            publication,
            self.measured_publication_context(),
        )
        .await
        .map_err(publish_error)
    }

    // formal: core — Retained repair supplies its existing correction reason and advance flag. | cma_usage::measured_publication_rules::measured_publication_plan
    pub(super) async fn publish_fenced(
        &self,
        session: &mut ClientSession,
        lease: &MeasuredLease,
        publication: &MeasuredPublication,
        reason: &str,
        advance: bool,
    ) -> Result<bool, TransactionEventError> {
        measured_publication::publish_fenced(
            self,
            session,
            lease,
            publication,
            reason,
            advance,
            self.measured_publication_context(),
        )
        .await
        .map_err(publish_error)
    }

    // formal: no decision — Carry the configured namespace, switch and existing error constructor.
    fn measured_publication_context(&self) -> MeasuredPublicationContext<'_, SandboxStoreError> {
        MeasuredPublicationContext {
            namespace: self.namespace(),
            completeness_enabled: self.completeness_enabled(),
            corrupt,
        }
    }
}

// formal: no decision — Use the original application representation for each Usage error variant.
fn publish_error(error: MeasuredPublicationError<SandboxStoreError>) -> TransactionEventError {
    use MeasuredPublicationError::*;
    use TransactionEventError::Domain;
    match error {
        Driver(error) => TransactionEventError::Driver(error),
        Completeness(error) => super::super::ports::map_usage_session_error(error),
        Record(error) => Domain(record_error(error)),
        AllocatedRecord => Domain(super::super::corrupt()),
        Corrupt => Domain(corrupt()),
        Conflict => Domain(SandboxStoreError::Conflict),
    }
}
