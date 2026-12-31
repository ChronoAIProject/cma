//! Pass the current Work Schema versions and session into Core Store renewal.
use cma_core_store::work_lease_renewal::{self as renewal, RenewalError};
use layer2_core::sandbox::store::{SandboxStoreError, WorkLeaseGrant};
use mongodb::bson::Document;

use super::work_publication::FenceError;
use super::work_schema::versions;

pub(super) async fn grant(
    rows: &mongodb::Collection<Document>,
    identity: Document,
    requested_until: &str,
    session: Option<&mut mongodb::ClientSession>,
) -> Result<Option<WorkLeaseGrant>, SandboxStoreError> {
    renewal::grant(rows, identity, requested_until, session, versions)
        .await
        .map_err(renewal_error)
}

pub(super) async fn grant_in_transaction(
    rows: &mongodb::Collection<Document>,
    identity: Document,
    requested_until: &str,
    session: &mut mongodb::ClientSession,
) -> Result<Option<WorkLeaseGrant>, FenceError> {
    renewal::grant_in_transaction(rows, identity, requested_until, session, versions)
        .await
        .map_err(|error| match error {
            RenewalError::Domain(error) => FenceError::Domain(error),
            RenewalError::Driver(error) => FenceError::Driver(error),
        })
}

pub(super) async fn renew(
    rows: &mongodb::Collection<Document>,
    identity: Document,
    requested_until: &str,
    session: Option<&mut mongodb::ClientSession>,
) -> Result<Option<String>, SandboxStoreError> {
    renewal::renew(rows, identity, requested_until, session, versions)
        .await
        .map_err(renewal_error)
}

fn renewal_error(error: RenewalError) -> SandboxStoreError {
    match error {
        RenewalError::Domain(error) => error,
        RenewalError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
    }
}
