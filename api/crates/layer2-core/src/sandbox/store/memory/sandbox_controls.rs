use super::*;
use crate::ids::SandboxCommandId;
use crate::sandbox::control::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use std::sync::Arc;

#[async_trait]
impl SandboxControlStore for InMemorySandboxStore {
    async fn reserve_sandbox_control(
        &self,
        record: SandboxControlRecord,
        authorization: Arc<SandboxControlAuthorization>,
        new_commitment: Result<(), crate::admission::AdmissionRefusal>,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        record.validate()?;
        if !record.queued() || authorization.envelope() != &record.envelope {
            return Err(SandboxControlError::Invalid);
        }
        if record.admission_audit
            != authorization
                .audit()
                .map_err(|_| SandboxControlError::Conflict)?
        {
            return Err(SandboxControlError::Conflict);
        }
        let mut state = self.lock();
        let snapshot = super::resource_access::snapshot(&state, &record.envelope.target())
            .map_err(|_| SandboxControlError::NotFound)?;
        authorization
            .validate_snapshot(&snapshot)
            .map_err(|_| SandboxControlError::Conflict)?;
        let key = (record.envelope.scope(), record.key_sha256.clone());
        if let Some(id) = state.sandbox_control_keys.get(&key) {
            let old = state
                .sandbox_controls
                .get(id)
                .ok_or(SandboxControlError::Corrupt)?;
            return record.replay(old.clone());
        }
        new_commitment.map_err(SandboxControlError::from)?;
        if record.envelope.expected_revision != snapshot.lineage.sandbox.revision
            || record.expired(&crate::now_rfc3339())?
        {
            return Err(SandboxControlError::Conflict);
        }
        if state
            .sandbox_controls
            .values()
            .any(|old| old.envelope.sandbox_id == record.envelope.sandbox_id && old.queued())
        {
            return Err(SandboxControlError::Busy);
        }
        if state
            .sandbox_controls
            .contains_key(&record.envelope.command_id)
        {
            return Err(SandboxControlError::Conflict);
        }
        let id = record.envelope.command_id.clone();
        authorization
            .require_current()
            .map_err(|_| SandboxControlError::Conflict)?;
        state.sandbox_control_keys.insert(key, id.clone());
        state.sandbox_controls.insert(id, record.clone());
        Ok(record)
    }

    async fn sandbox_control(
        &self,
        id: &SandboxCommandId,
    ) -> Result<Option<SandboxControlRecord>, SandboxControlError> {
        let value = self.lock().sandbox_controls.get(id).cloned();
        if let Some(value) = &value {
            value.validate()?;
        }
        Ok(value)
    }

    async fn queued_sandbox_controls(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxControlRecord>, SandboxControlError> {
        PageRequest::new(page.limit, page.cursor.clone())
            .map_err(|_| SandboxControlError::Invalid)?;
        let state = self.lock();
        let mut rows: Vec<_> = state
            .sandbox_controls
            .values()
            .filter(|record| {
                record.queued()
                    && page
                        .cursor
                        .as_deref()
                        .is_none_or(|cursor| record.envelope.command_id.as_str() > cursor)
            })
            .cloned()
            .collect();
        rows.sort_by(|left, right| left.envelope.command_id.cmp(&right.envelope.command_id));
        rows.truncate(usize::from(page.limit) + 1);
        for row in &rows {
            row.validate()?;
        }
        let more = rows.len() > usize::from(page.limit);
        rows.truncate(usize::from(page.limit));
        let next = more.then(|| {
            rows.last()
                .expect("positive page")
                .envelope
                .command_id
                .to_string()
        });
        Ok(Page { items: rows, next })
    }

    async fn finish_sandbox_control(
        &self,
        record: &SandboxControlRecord,
        _attempt: Option<&str>,
        decision: SandboxControlDecision,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        let authorization = match decision {
            SandboxControlDecision::Apply(proof) => proof,
            SandboxControlDecision::Reject(reason) => {
                let next = record.rejected(reason, &crate::now_rfc3339())?;
                let mut state = self.lock();
                require_record(&state, record)?;
                state
                    .sandbox_controls
                    .insert(record.envelope.command_id.clone(), next.clone());
                return Ok(next);
            }
        };
        record.validate()?;
        if authorization.envelope() != &record.envelope {
            return Err(SandboxControlError::Conflict);
        }
        let mut state = self.lock();
        require_record(&state, record)?;
        let snapshot = super::resource_access::snapshot(&state, &record.envelope.target())
            .map_err(|_| SandboxControlError::NotFound)?;
        authorization
            .validate_snapshot(&snapshot)
            .map_err(|_| SandboxControlError::Conflict)?;
        let timestamp = crate::now_rfc3339();
        let at = timestamp.as_str();
        let kind = match record.envelope.command {
            SandboxControl::Pause => MajorOpKind::PauseSandbox,
            SandboxControl::Revive => MajorOpKind::ReviveSandbox,
            SandboxControl::Retire => MajorOpKind::RetireSandbox,
        };
        let at_ms = crate::seconds_from_rfc3339(at)
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(|seconds| seconds.checked_mul(1_000))
            .ok_or(SandboxControlError::Corrupt)?;
        let lease = ActiveOpLease::successor(
            snapshot.lineage.sandbox.operation_lease(),
            record.envelope.command_id.to_string(),
            kind,
            "memory-sandbox-control".into(),
            at_ms,
        );
        let plan = plan_sandbox_control(record, &snapshot.lineage.sandbox, at, lease)?;
        let mut candidate = state.clone();
        let mut next = record.clone();
        next.revision = 2;
        match plan {
            SandboxControlPlan::Reject(reason) => next = record.rejected(reason, at)?,
            SandboxControlPlan::NoChange { disposition } => {
                next.status = SandboxControlStatus::Applied {
                    at: at.into(),
                    sandbox_revision: snapshot.lineage.sandbox.revision,
                    disposition,
                };
                next.execution_audit = Some(
                    authorization
                        .audit()
                        .map_err(|_| SandboxControlError::Conflict)?,
                );
            }
            SandboxControlPlan::Transition { sandbox, event } => {
                next.status = SandboxControlStatus::Applied {
                    at: at.into(),
                    sandbox_revision: sandbox.revision,
                    disposition: SandboxControlDisposition::Scheduled,
                };
                next.execution_audit = Some(
                    authorization
                        .audit()
                        .map_err(|_| SandboxControlError::Conflict)?,
                );
                candidate.sandboxes.insert(sandbox.id.clone(), *sandbox);
                super::transactions::pause_parking::record_cancellation(
                    &mut candidate,
                    &snapshot.lineage.sandbox,
                    &event,
                )
                .map_err(lifecycle_store_error)?;
                append_sandbox_event(
                    &mut candidate,
                    &record.envelope.sandbox_id,
                    at.into(),
                    event,
                )
                .map_err(|_| SandboxControlError::Corrupt)?;
                super::transactions::pause_parking::stage_admission(
                    &mut candidate,
                    &snapshot.lineage.sandbox,
                    at,
                )
                .map_err(lifecycle_store_error)?;
                super::transactions::revive_admission::stage_admission(
                    &mut candidate,
                    &snapshot.lineage.sandbox,
                    None,
                )
                .map_err(lifecycle_store_error)?;
            }
        }
        next.validate()?;
        authorization
            .require_current()
            .map_err(|_| SandboxControlError::Conflict)?;
        candidate
            .sandbox_controls
            .insert(record.envelope.command_id.clone(), next.clone());
        *state = candidate;
        Ok(next)
    }
}

fn lifecycle_store_error(error: SandboxStoreError) -> SandboxControlError {
    match error {
        SandboxStoreError::Conflict => SandboxControlError::Conflict,
        _ => SandboxControlError::Corrupt,
    }
}

fn require_record(
    state: &State,
    expected: &SandboxControlRecord,
) -> Result<(), SandboxControlError> {
    expected.validate()?;
    if !expected.queued()
        || state.sandbox_controls.get(&expected.envelope.command_id) != Some(expected)
    {
        return Err(SandboxControlError::Conflict);
    }
    Ok(())
}
