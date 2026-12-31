//! Receipt and historical-event reads for failed Sandbox lifecycle admission.

use std::{collections::BTreeMap, time::Duration};

use futures_util::TryStreamExt;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{
    Sandbox, SandboxEvent, SandboxEventKind, SandboxLifecycleAdmission, SandboxStatus,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;

use crate::{sandbox_control_storage::records, CoreStore};

pub mod rules;
use rules::{
    applied_admission_receipt, executing_receipt_lookup, failed_admission_history,
    matches_failed_admission_snapshot,
};

type SandboxDecoder = fn(&Document) -> Result<Sandbox, SandboxStoreError>;
type EventDecoder = fn(&Document) -> Result<SandboxEvent, SandboxStoreError>;

impl CoreStore {
    // formal: core — Read executing receipts by their exact command ids and all other admissions from history. | sandbox_storage::failed_admission::rules::executing_receipt_lookup
    pub async fn read_sandbox_lifecycle_admissions(
        &self,
        sandboxes: &[&Sandbox],
        read_sandbox: SandboxDecoder,
        read_event: EventDecoder,
    ) -> Result<BTreeMap<SandboxId, SandboxLifecycleAdmission>, SandboxStoreError> {
        let mut admissions = BTreeMap::new();
        let mut executing = BTreeMap::new();
        let mut ids = Vec::new();
        for &sandbox in sandboxes {
            if let Some(id) = SandboxLifecycleAdmission::executing_command(sandbox) {
                executing.insert(&sandbox.id, sandbox);
                ids.push(id);
            } else if let Some(admission) = self
                .read_sandbox_admission_history(sandbox, read_sandbox, read_event)
                .await?
            {
                admissions.insert(sandbox.id.clone(), admission);
            }
        }
        let Some(lookup) = executing_receipt_lookup(ids, MAX_PAGE_SIZE) else {
            return Ok(admissions);
        };
        let mut receipts = self
            .sandbox_controls()
            .find(doc! { (lookup.field): { (lookup.set_operator): lookup.ids } })
            .batch_size(lookup.batch_size)
            .max_time(Duration::from_secs(2))
            .await
            .map_err(unavailable)?;
        while let Some(row) = receipts.try_next().await.map_err(unavailable)? {
            let record = records::read(&row)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            if let Some(admission) = executing
                .get(&record.envelope.sandbox_id)
                .and_then(|sandbox| SandboxLifecycleAdmission::from_applied(sandbox, &record))
            {
                admissions.insert(record.envelope.sandbox_id, admission);
            }
        }
        Ok(admissions)
    }

    // formal: core — Read the lifecycle boundaries and receipts of the unchanged Sandbox on one snapshot session. | sandbox_storage::failed_admission::rules::matches_failed_admission_snapshot
    async fn read_sandbox_admission_history(
        &self,
        sandbox: &Sandbox,
        read_sandbox: SandboxDecoder,
        read_event: EventDecoder,
    ) -> Result<Option<SandboxLifecycleAdmission>, SandboxStoreError> {
        let sandboxes = self.sandboxes();
        let mut session = sandboxes
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let current = sandboxes
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .max_time(Duration::from_secs(2))
            .await
            .map_err(unavailable)?;
        if !matches_failed_admission_snapshot(
            current.as_ref(),
            sandbox,
            read_sandbox,
            |stored, requested| stored == requested,
        )? {
            return Ok(None);
        }
        let (filter, sort, limit) = history_documents(sandbox.id.as_str());
        let mut cursor = self
            .sandbox_events()
            .find(filter)
            .sort(sort)
            .limit(limit)
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .max_time(Duration::from_secs(2))
            .await
            .map_err(unavailable)?;
        let mut transitions = Vec::new();
        while let Some(document) = cursor
            .next(&mut session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            transitions.push(read_event(&document)?);
        }
        let Some(event) = SandboxLifecycleAdmission::event(sandbox, &transitions) else {
            return Ok(None);
        };
        let SandboxEventKind::StatusChanged { to, .. } = event.kind else {
            return Ok(None);
        };
        let mut controls = Vec::new();
        if let Some((filter, limit)) =
            applied_receipt_document(sandbox.id.as_str(), to, &event.appended_at)
        {
            let mut cursor = self
                .sandbox_controls()
                .find(filter)
                .limit(limit)
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .max_time(Duration::from_secs(2))
                .await
                .map_err(unavailable)?;
            while let Some(document) = cursor
                .next(&mut session)
                .await
                .transpose()
                .map_err(unavailable)?
            {
                controls.push(
                    records::read(&document)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
                );
            }
        }
        Ok(SandboxLifecycleAdmission::from_history(
            sandbox,
            &transitions,
            &controls,
        ))
    }
}

// formal: core — Render the exact Sandbox and lifecycle boundary selector, descending sequence and row limit. | BSON Document | Preserve the original snapshot history query coordinates. | sandbox_storage::failed_admission::rules::failed_admission_history
pub fn history_documents(sandbox: &str) -> (Document, Document, i64) {
    let plan = failed_admission_history(sandbox);
    (
        doc! {
            (plan.sandbox_field): plan.sandbox,
            (plan.kind_field): { (plan.membership): plan.boundaries.to_vec() },
        },
        doc! { (plan.sequence_field): plan.sequence_order },
        plan.limit,
    )
}

// formal: core — Read the exact applied and scheduled receipt of the matching Sandbox, command and time. | BSON Document | Apply the original transition refusal and query limit. | sandbox_storage::failed_admission::rules::applied_admission_receipt
pub fn applied_receipt_document(
    sandbox: &str,
    status: SandboxStatus,
    at: &str,
) -> Option<(Document, i64)> {
    let plan = applied_admission_receipt(sandbox, status, at)?;
    Some((
        doc! {
            (plan.sandbox_field): plan.sandbox, (plan.queued_field): plan.queued,
            (plan.command_field): plan.command, (plan.status_field): plan.status,
            (plan.disposition_field): plan.disposition, (plan.time_field): plan.at,
        },
        plan.limit,
    ))
}

// formal: no decision — Preserve the driver text in the existing Unavailable error.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
