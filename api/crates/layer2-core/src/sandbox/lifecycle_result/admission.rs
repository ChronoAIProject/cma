use super::super::{
    control::{
        SandboxControl, SandboxControlDisposition, SandboxControlRecord, SandboxControlStatus,
    },
    lifecycle::MajorOpKind,
    Sandbox, SandboxEvent, SandboxEventKind, SandboxStatus,
};

/// Read-only evidence reconstructed from the predecessor's aggregate and history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxLifecycleAdmission {
    pub operation_id: String,
    pub requested_at: String,
}

impl SandboxLifecycleAdmission {
    /// A queued control keeps its durable receipt identity when it takes custody.
    pub fn uses_command_receipt(sandbox: &Sandbox) -> bool {
        matches!(
            sandbox.status,
            SandboxStatus::Pausing
                | SandboxStatus::Reviving
                | SandboxStatus::Retiring
                | SandboxStatus::Failed
        ) && sandbox.operation_lease().is_some_and(|lease| {
            matches!(
                lease.op_kind,
                MajorOpKind::PauseSandbox | MajorOpKind::ReviveSandbox | MajorOpKind::RetireSandbox
            ) && lease.op_id.starts_with("scmd_")
        })
    }

    /// An in-flight durable control names its immutable receipt even after the
    /// worker has advanced the stored aggregate beyond this authorized view.
    pub fn executing_command(sandbox: &Sandbox) -> Option<&str> {
        let lease = sandbox.in_flight_operation()?;
        Self::uses_command_receipt(sandbox).then_some(lease.op_id.as_str())
    }

    pub fn from_applied(sandbox: &Sandbox, record: &SandboxControlRecord) -> Option<Self> {
        let lease = sandbox.operation_lease()?;
        let command = match lease.op_kind {
            MajorOpKind::PauseSandbox => SandboxControl::Pause,
            MajorOpKind::ReviveSandbox => SandboxControl::Revive,
            MajorOpKind::RetireSandbox => SandboxControl::Retire,
            _ => return None,
        };
        let SandboxControlStatus::Applied {
            at,
            sandbox_revision,
            disposition: SandboxControlDisposition::Scheduled,
        } = &record.status
        else {
            return None;
        };
        let envelope = &record.envelope;
        let owner = match &envelope.owner {
            crate::resource_access::ResourceOwner::Person { subject }
            | crate::resource_access::ResourceOwner::Organization { subject } => subject,
        };
        if record.validate().is_err()
            || envelope.command_id.as_str() != lease.op_id
            || envelope.command != command
            || envelope.sandbox_id != sandbox.id
            || envelope.sandbox_created_at != sandbox.created_at
            || owner != &sandbox.owner
            || *sandbox_revision > sandbox.revision
            || sandbox
                .lifecycle
                .interruption
                .as_ref()
                .is_some_and(|loss| loss.detected_at >= *at)
        {
            return None;
        }
        Some(Self {
            operation_id: lease.op_id.clone(),
            requested_at: record.admitted_at.clone(),
        })
    }

    pub fn is_boundary(event: &SandboxEvent) -> bool {
        matches!(
            event.kind,
            SandboxEventKind::StatusChanged { .. }
                | SandboxEventKind::RuntimeRecoveryAdmitted { .. }
                | SandboxEventKind::Revived
                | SandboxEventKind::Rotated { .. }
        )
    }

    /// The latest three lifecycle boundaries, newest first, must come from the
    /// same snapshot as the executing or failed aggregate. Completion invalidates old admissions.
    pub fn event<'a>(
        sandbox: &Sandbox,
        transitions: &'a [SandboxEvent],
    ) -> Option<&'a SandboxEvent> {
        if sandbox.status != SandboxStatus::Failed && !Self::uses_command_receipt(sandbox) {
            return None;
        }
        let lease = sandbox.operation_lease()?;
        let mut events = transitions.iter();
        let mut event = events.next()?;
        let failed_from = if let SandboxEventKind::StatusChanged {
            from,
            to: SandboxStatus::Failed,
        } = event.kind
        {
            event = events.next()?;
            Some(from)
        } else {
            None
        };
        let SandboxEventKind::StatusChanged { to, .. } = event.kind else {
            return None;
        };
        let expected_kind = match to {
            SandboxStatus::Pausing => MajorOpKind::PauseSandbox,
            SandboxStatus::Reviving => MajorOpKind::ReviveSandbox,
            SandboxStatus::Retiring => MajorOpKind::RetireSandbox,
            SandboxStatus::Rotating => MajorOpKind::UpdateSandboxImage,
            _ => return None,
        };
        if (sandbox.status != SandboxStatus::Failed && (failed_from.is_some() || sandbox.status != to))
            || lease.op_kind != expected_kind
            || failed_from.is_some_and(|from| from != to)
            || event.sandbox_id != sandbox.id
            || crate::seconds_from_rfc3339(&event.appended_at).is_none()
            // Runtime loss may replace authority without a status transition.
            || sandbox.lifecycle.interruption.as_ref().is_some_and(|interruption| interruption.detected_at >= event.appended_at)
        {
            return None;
        }
        Some(event)
    }

    pub fn from_history(
        sandbox: &Sandbox,
        transitions: &[SandboxEvent],
        controls: &[SandboxControlRecord],
    ) -> Option<Self> {
        let event = Self::event(sandbox, transitions)?;
        let lease = sandbox.operation_lease()?;
        let SandboxEventKind::StatusChanged { to, .. } = event.kind else {
            return None;
        };
        let command = match to {
            SandboxStatus::Pausing => Some(SandboxControl::Pause),
            SandboxStatus::Reviving => Some(SandboxControl::Revive),
            SandboxStatus::Retiring => Some(SandboxControl::Retire),
            _ => None,
        };
        let mut matching = controls.iter().filter(|record| {
            record.envelope.sandbox_id == sandbox.id
                && Some(record.envelope.command) == command
                && matches!(&record.status, SandboxControlStatus::Applied {
                    at, disposition: SandboxControlDisposition::Scheduled, ..
                } if at == &event.appended_at)
        });
        if let Some(record) = matching.next() {
            // A receipt has application time, not event sequence. If another
            // boundary shares that time, it might belong to the prior operation.
            if transitions.iter().any(|previous| {
                previous.seq < event.seq && previous.appended_at >= event.appended_at
            }) || matching.next().is_some()
            {
                return None;
            }
            return Self::from_applied(sandbox, record);
        }
        // Without a command ID to join on, require the boundary to share
        // the original admission time derived from the durable deadline.
        if crate::seconds_from_rfc3339(&event.appended_at)
            != Some(super::lease_started_at(lease)?.as_secs())
        {
            return None;
        }
        Some(Self {
            operation_id: lease.op_id.clone(),
            requested_at: event.appended_at.clone(),
        })
    }
}
