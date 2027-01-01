//! Sample the task audit on one read-only snapshot.
use super::{
    cohort_rules::{audit_snapshot_abort, audit_snapshot_recheck, CollectionIdentity},
    sample, AuditEvidencePort, Phase, Report, Result, SampleTiming, Selection,
};
use crate::CoreStore;
use mongodb::{bson::Binary, options::ReadConcern, ClientSession, Database};
use std::{
    future::Future,
    time::{SystemTime, UNIX_EPOCH},
};

/// Use the existing index qualification and guarded terminal commands.
pub trait AuditSnapshotPort: AuditEvidencePort {
    fn command_cohort_identity(
        &self,
        database: &Database,
    ) -> impl Future<Output = Result<Binary>> + Send;

    fn abort_snapshot(
        &self,
        session: &mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<()>> + Send;
}

impl CoreStore {
    // formal: blocked — Supply the sample's observed time and opening identity. | System clock, MongoDB index read and Tokio timeout | Decided by audit_sample_deadline, audit_sample_outcome and audit_bounds in task_audit::rules. | task_audit::an_audit_rechecks_its_index_and_ends_its_snapshot
    pub async fn observe_task_audit(
        &self,
        port: &impl AuditSnapshotPort,
        selection: &Selection,
    ) -> Result<Report> {
        sample(async |timing| {
            let observed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "invalid_selection")?
                .as_secs();
            let database = self.audit_database();
            let identity = port
                .command_cohort_identity(&database)
                .await
                .map_err(|_| "database")?;
            self.observe_audit_snapshot(port, selection, observed, &identity, timing)
                .await
        })
        .await
    }

    // formal: no decision — Use the owned command collection's client and namespace.
    fn audit_database(&self) -> Database {
        let commands = self.command_rows();
        commands.client().database(&commands.namespace().db)
    }

    #[doc(hidden)]
    // formal: blocked — Read the cohort on one snapshot session between both observed identities. | MongoDB driver | Decided by task_audit::cohort_rules::audit_snapshot_recheck and task_audit::cohort_rules::audit_snapshot_abort. | task_audit::an_audit_rechecks_its_index_and_ends_its_snapshot
    pub async fn observe_audit_snapshot(
        &self,
        port: &impl AuditSnapshotPort,
        selection: &Selection,
        observed: u64,
        identity: &Binary,
        timing: &mut SampleTiming,
    ) -> Result<Report> {
        timing.enter(Phase::SnapshotSetup);
        let bounds = selection.bounds(observed)?;
        let database = self.audit_database();
        let mut session = database
            .client()
            .start_session()
            .await
            .map_err(|_| "database")?;
        // Work transaction setup can publish an authority fence. This audit
        // uses a driver snapshot and guarded abort on the same session.
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .await
            .map_err(|_| "database")?;
        let result = async {
            let report = self
                .read_task_audit(port, selection, bounds, observed, &mut session, timing)
                .await?;
            // A drop before the snapshot's first read can make the hinted
            // count and find return a false healthy zero.
            timing.enter(Phase::IndexRecheck);
            let current = port
                .command_cohort_identity(&database)
                .await
                .map_err(|_| "database")?;
            audit_snapshot_recheck(
                report,
                CollectionIdentity {
                    subtype: identity.subtype.into(),
                    bytes: &identity.bytes,
                },
                CollectionIdentity {
                    subtype: current.subtype.into(),
                    bytes: &current.bytes,
                },
            )
        }
        .await;
        timing.enter(Phase::TransactionAbort);
        audit_snapshot_abort(result, port.abort_snapshot(&mut session).await)
    }
}
