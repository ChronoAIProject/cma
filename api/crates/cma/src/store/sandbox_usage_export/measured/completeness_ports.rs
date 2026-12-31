use super::freeze::{Manifest, MeasuredPublication};
use super::{corrupt, keys, transaction, unavailable, CaptureStore, FactHead, MeasuredStream};
use crate::store::sandbox_events::TransactionEventError;
use cma_usage::{
    allocated_project::ProjectError,
    completeness_delivery_storage::{
        measured::MeasuredStatementInput, measured_rebuild::RetainedMeasuredManifest,
        CompletenessStorage, MinuteOutcome,
    },
    measured_completeness_rules::measured_rebuild_finish,
    sandbox_metrics::Binding,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::ClientSession;

use super::super::ports::map_usage_session_error;

fn retained_manifest_fields(manifest: &Manifest) -> RetainedMeasuredManifest<'_> {
    RetainedMeasuredManifest {
        version: manifest.version,
        hold: manifest.hold.as_deref(),
        stream: &manifest.input.stream,
        input: MeasuredStatementInput {
            minute: manifest.input.minute,
            mapping_revision: manifest.input.mapping_revision,
            captures: &manifest.input.captures,
            bindings: &manifest.input.bindings,
            resource: &manifest.input.resource,
            frozen: manifest.frozen.as_ref(),
        },
    }
}

fn measured_binding_segments(manifest: &Manifest) -> Vec<Binding> {
    manifest
        .input
        .binding_segments()
        .into_iter()
        .map(|(_, binding)| binding)
        .collect()
}

impl CaptureStore {
    pub(super) async fn stage_measured_hold(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        publication: &MeasuredPublication,
    ) -> Result<(), TransactionEventError> {
        let manifest = &publication.manifest;
        CompletenessStorage::new(self, self.namespace())
            .stage_measured_hold(
                session,
                stream,
                manifest.input.minute,
                manifest.input.mapping_revision,
                manifest.hold.as_deref(),
                corrupt,
            )
            .await
            .map_err(map_usage_session_error)
    }

    pub(super) async fn stage_measured_completeness(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        manifest: &Manifest,
        head: &FactHead,
    ) -> Result<MinuteOutcome, TransactionEventError> {
        CompletenessStorage::new(self, self.namespace())
            .stage_measured_completeness(
                session,
                stream,
                &retained_manifest_fields(manifest).input,
                head,
                &|| measured_binding_segments(manifest),
                corrupt,
            )
            .await
            .map_err(map_usage_session_error)
    }

    pub(super) async fn record_measured_completeness(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        minute: u64,
        head: &FactHead,
        outcome: MinuteOutcome,
    ) -> Result<(), TransactionEventError> {
        CompletenessStorage::new(self, self.namespace())
            .record_measured_completeness(session, stream, minute, head, outcome)
            .await
            .map_err(map_usage_session_error)
    }

    pub(crate) async fn rebuild_measured_completeness(&self) -> Result<(), SandboxStoreError> {
        let storage = CompletenessStorage::new(self, self.namespace());
        let Some(target) = storage
            .next_due_measured_rebuild(
                self.completeness_enabled(),
                || unavailable("rebuild row"),
                corrupt,
            )
            .await
            .map_err(rebuild_poll_error)?
        else {
            return Ok(());
        };
        let Some(lease) = self
            .claim_measured(&keys::stream(self.namespace(), &target.source))
            .await?
        else {
            return storage
                .defer_measured_rebuild(&target)
                .await
                .map_err(rebuild_poll_error);
        };
        let result = transaction::run(
            self,
            (self, &lease, target.minute),
            |&(store, lease, minute), session| {
                Box::pin(async move {
                    store.fence_measured(session, lease).await?;
                    CompletenessStorage::new(store, store.namespace())
                        .rebuild_measured_in(
                            session,
                            &lease.stream,
                            minute,
                            retained_manifest_fields,
                            measured_binding_segments,
                            corrupt,
                        )
                        .await
                        .map_err(map_usage_session_error)
                })
            },
        )
        .await;
        let release = self.release_measured(&lease).await;
        measured_rebuild_finish(result, release)
    }
}

fn rebuild_poll_error(error: ProjectError<SandboxStoreError>) -> SandboxStoreError {
    match map_usage_session_error(error) {
        TransactionEventError::Domain(error) => error,
        TransactionEventError::Driver(error) => unavailable(error),
    }
}

#[cfg(test)]
#[test]
fn measured_rebuild_retains_allocated_codec_and_measured_custody_diagnostics() {
    let codec = map_usage_session_error(ProjectError::Corrupt);
    let custody = map_usage_session_error(ProjectError::Fence(corrupt()));
    assert!(matches!(
        codec,
        TransactionEventError::Domain(SandboxStoreError::Corrupt(message))
            if message == "allocated usage evidence integrity conflict"
    ));
    assert!(matches!(
        custody,
        TransactionEventError::Domain(SandboxStoreError::Corrupt(message))
            if message == "measured usage evidence integrity conflict"
    ));
}
