use super::*;
use cma_usage::measured_discovery_storage::{self, DiscoveryError, DiscoveryRequest, DiscoverySource, DiscoverySources};
use layer2_core::operation_keys::DeterministicKeyTree;

struct AllocatedDiscoverySources;

impl DiscoverySources for AllocatedDiscoverySources {
    type Error = SandboxStoreError;

    // formal: core — Use the retained BSON record decoder before the exact discovery authority check. | measured_discovery_plan::discovery_authority_matches
    fn decode_authority(&self, row: &Document) -> Result<Authority, Self::Error> {
        decode(row)
    }

    // formal: core — Project the checked allocated record for the Usage issuer and initial minute rules. | measured_discovery_plan::discovery_issuer_matches | measured_discovery_plan::discovery_minute
    fn decode_source(&self, row: &Document) -> Result<DiscoverySource, Self::Error> {
        let row = Stream::read(row)?;
        Ok(DiscoverySource {
            id: row.id,
            source_epoch: row.source_epoch,
            namespace: row.namespace,
            owner: row.owner,
            owner_issuer: row.owner_issuer,
            sandbox_id: row.sandbox_id,
            capture_start: row.capture_start,
            tracking_started_at: row.tracking_started_at,
        })
    }

    // formal: no decision — Use the same deterministic record ID formatter with the original source components.
    fn measured_stream_id(&self, source: &DiscoverySource) -> String {
        let identity = DeterministicKeyTree::new(&source.id, &source.source_epoch, 0);
        super::super::payload::billing_id(&identity, "measured-stream", &source.namespace)
    }
}

// formal: core — Preserve the driver error for the transaction runner and map each domain error through the existing store adapter. | measured_discovery_plan::discovery_authority_matches | measured_discovery_plan::discovery_resume
fn transaction_error(error: DiscoveryError<SandboxStoreError>) -> TransactionEventError {
    use TransactionEventError::{Domain, Driver};
    match error {
        DiscoveryError::Driver(error) => Driver(error),
        DiscoveryError::Source(error) => Domain(error),
        DiscoveryError::Record(error) => Domain(record_error(error)),
        DiscoveryError::Key(error) => Domain(keys::key_error(error)),
        DiscoveryError::Corrupt => Domain(corrupt()),
    }
}

impl CaptureStore {
    // formal: core — Keep the same MongoDB clock sample and transaction runner for the exact discovery plan. | measured_discovery_plan::discovery_authority_matches | measured_discovery_plan::discovery_resume
    pub(crate) async fn discover_measured(&self) -> Result<(), SandboxStoreError> {
        let now = super::lease::server_now(self).await?;
        transaction::run(self, (self, now), |&(store, now), session| {
            Box::pin(async move {
                measured_discovery_storage::discover_measured(
                    &store.collection(INVENTORY),
                    &store.collection(STREAMS),
                    DiscoveryRequest {
                        namespace: &store.config.namespace,
                        owner_issuer: &store.config.owner_issuer,
                        now,
                    },
                    &AllocatedDiscoverySources,
                    session,
                )
                .await
                .map_err(transaction_error)
            })
        })
        .await
    }

    // formal: core — Delegate the same-session schedule cursor read and write. | measured_discovery_plan::measured_schedule_cursor
    pub(crate) async fn next_measured_page(&self) -> Result<Vec<String>, SandboxStoreError> {
        transaction::run(self, self, |store, session| {
            Box::pin(async move {
                measured_discovery_storage::next_measured_page(
                    &store.collection(INVENTORY),
                    &store.config.namespace,
                    session,
                )
                .await
                .map_err(transaction_error)
            })
        })
        .await
    }
}
