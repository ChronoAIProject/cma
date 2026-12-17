use super::*;
use layer2_core::sandbox::{lifecycle::MajorOpKind, Sandbox};

impl AgentAccessWorker {
    pub(super) async fn paused(
        &self,
        record: &AgentAccessRecord,
        sandbox: &Sandbox,
    ) -> Result<(), AgentAccessError> {
        let expected = record
            .progress
            .pause_operation_id
            .as_deref()
            .ok_or(AgentAccessError::Invalid)?;
        require_latest_operation(sandbox, expected, MajorOpKind::PauseSandbox)?;
        if sandbox.status == SandboxStatus::Pausing {
            return Ok(());
        }
        if sandbox.status != SandboxStatus::Paused {
            return Err(AgentAccessError::Invalid);
        }
        if sandbox.runtime.is_none() && settled(sandbox) {
            self.advance(record, Phase::Granting).await?;
        }
        Ok(())
    }

    pub(super) async fn grant(
        &self,
        record: &AgentAccessRecord,
        sandbox: &Sandbox,
    ) -> Result<(), AgentAccessError> {
        require_latest_operation(
            sandbox,
            record
                .progress
                .pause_operation_id
                .as_deref()
                .ok_or(AgentAccessError::Invalid)?,
            MajorOpKind::PauseSandbox,
        )?;
        let approved = record.approved_services()?;
        if sandbox.status != SandboxStatus::Paused
            || sandbox
                .credential
                .effective_reaches()
                .iter()
                .any(|service| !approved.contains(service))
        {
            return Err(AgentAccessError::Invalid);
        }
        if !self.connections_ready(record).await? {
            return Ok(());
        }
        // Grant, parent event, generation floor and phase share the same lease
        // transaction. A timed-out worker cannot grant after a later decision.
        self.store
            .grant_access_request_services(record.lease.as_ref().ok_or(AgentAccessError::Conflict)?)
            .await?;
        Ok(())
    }

    pub(super) async fn revive(
        &self,
        record: &AgentAccessRecord,
        sandbox: &Sandbox,
    ) -> Result<(), AgentAccessError> {
        let revival = record.progress.revive_operation_id.as_deref();
        if let Some(expected) = revival {
            require_latest_operation(sandbox, expected, MajorOpKind::ReviveSandbox)?;
        } else {
            let expected = record
                .progress
                .pause_operation_id
                .as_deref()
                .ok_or(AgentAccessError::Invalid)?;
            require_latest_operation(sandbox, expected, MajorOpKind::PauseSandbox)?;
            if sandbox.status != SandboxStatus::Paused {
                return Err(AgentAccessError::Invalid);
            }
            if sandbox.runtime.is_some() || !settled(sandbox) {
                return Ok(());
            }
        }
        if !matches_approved_scope(sandbox, record.approved_services()?) {
            tracing::info!(
                sandbox_id = %sandbox.id,
                access_request_id = %record.id,
                "Sandbox service scope differs from owner approval"
            );
            return Err(AgentAccessError::Invalid);
        }
        if !self.connections_ready(record).await? {
            return Ok(());
        }
        if revival.is_none() {
            // Persist the exact revival operation with its workflow lease before
            // the ordinary lifecycle worker performs any runtime effects.
            self.store
                .schedule_access_request_revival(
                    record.lease.as_ref().ok_or(AgentAccessError::Conflict)?,
                )
                .await?;
            return Ok(());
        }
        if sandbox.status == SandboxStatus::Reviving {
            return Ok(());
        }
        if sandbox.status != SandboxStatus::Active {
            return Err(AgentAccessError::Invalid);
        }
        if !settled(sandbox) {
            return Ok(());
        }
        let floor = record
            .progress
            .grant_generation_floor
            .ok_or(AgentAccessError::Invalid)?;
        let Some(current) = &sandbox.credential.current else {
            return Ok(());
        };
        let Some(runtime) = &sandbox.runtime else {
            return Ok(());
        };
        if !sandbox.credential.delivered || current.generation <= floor {
            return Ok(());
        }
        let mut progress = record.progress.clone();
        progress.delivered_credential = Some(current.clone());
        progress.delivered_runtime = Some(runtime.clone());
        self.store
            .advance_access_request(
                record.lease.as_ref().ok_or(AgentAccessError::Conflict)?,
                Phase::Reviving,
                Phase::Notifying,
                progress,
            )
            .await?;
        Ok(())
    }
}

fn matches_approved_scope(sandbox: &Sandbox, approved: &[layer2_core::ServiceId]) -> bool {
    sandbox.credential.effective_reaches() == approved
}

fn require_latest_operation(
    sandbox: &Sandbox,
    expected: &str,
    kind: MajorOpKind,
) -> Result<(), AgentAccessError> {
    sandbox
        .operation_lease()
        .filter(|lease| lease.op_id == expected && lease.op_kind == kind)
        .map(|_| ())
        .ok_or(AgentAccessError::Invalid)
}

pub(super) fn settled(sandbox: &Sandbox) -> bool {
    if sandbox.lifecycle.checkpoint_capture.is_some() || sandbox.credential.pending.is_some() {
        return false;
    }
    match sandbox.status {
        SandboxStatus::Active => sandbox.pause_eligibility().is_ok(),
        SandboxStatus::Paused => sandbox.revive_eligibility().is_ok(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_access_fixtures;
    use layer2_core::sandbox::lifecycle::ActiveOpLease;

    #[test]
    fn consented_revival_requires_exact_approved_scope() {
        use layer2_core::ServiceId;
        let mut sandbox = agent_access_fixtures::sandbox("scope");
        let approved = [ServiceId::new("approved-service")];
        sandbox.credential.reaches.clear();
        assert!(!matches_approved_scope(&sandbox, &approved));
        sandbox.credential.reaches = approved.to_vec();
        assert!(matches_approved_scope(&sandbox, &approved));
        sandbox
            .credential
            .reaches
            .push(ServiceId::new("extra-service"));
        assert!(!matches_approved_scope(&sandbox, &approved));
    }

    #[test]
    fn a_newer_completed_lifecycle_cannot_leave_old_access_work_applying() {
        for (status, kind) in [
            (SandboxStatus::Paused, MajorOpKind::PauseSandbox),
            (SandboxStatus::Active, MajorOpKind::ReviveSandbox),
        ] {
            let mut sandbox = agent_access_fixtures::sandbox("superseded");
            sandbox.status = status;
            let expected = "admitted-access-operation";
            assert_eq!(
                require_latest_operation(&sandbox, expected, kind),
                Err(AgentAccessError::Invalid)
            );
            let first =
                ActiveOpLease::successor(None, expected.into(), kind, "first".into(), 0).unwrap();
            let takeover = first
                .take_over("successor".into(), first.lease_until_ms)
                .unwrap();
            sandbox.hydrate_operation_lease(Some(takeover.clone()));
            assert!(require_latest_operation(&sandbox, expected, kind).is_ok());
            assert_eq!(
                require_latest_operation(&sandbox, expected, MajorOpKind::RetireSandbox),
                Err(AgentAccessError::Invalid)
            );
            let newer = ActiveOpLease::successor(
                Some(&takeover),
                "next-owner-operation".into(),
                kind,
                "successor".into(),
                takeover.lease_until_ms,
            )
            .unwrap();
            // Another operation can settle to the same resource status.
            sandbox.hydrate_operation_lease(Some(newer));
            assert_eq!(
                require_latest_operation(&sandbox, expected, kind),
                Err(AgentAccessError::Invalid)
            );
        }
    }
}
