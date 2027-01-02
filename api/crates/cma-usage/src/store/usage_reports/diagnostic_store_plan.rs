use crate::diagnostic_freshness::{infrastructure_read, InfrastructureRead};
use crate::diagnostic_identity::{diagnostic_start, DiagnosticBinding};
use crate::sandbox_metrics::{Binding, BindingKind, Infrastructure, ProofStatus};

/// The store uses exactly the field set of Binding's derived equality.
/// Exhaustive destructuring makes new Binding fields require a review here.
// formal: no decision — Project the source fields, enum tags and optional binary64 bits.
pub(super) fn diagnostic_binding(binding: &Binding) -> DiagnosticBinding<'_> {
    let Binding {
        id,
        schema_version,
        revision,
        deployment,
        cluster,
        namespace,
        native_sandbox_uid,
        claim_uid,
        sandbox_id,
        owner_subject,
        pod_name,
        pod_uid,
        runtime_container_id,
        restart_count,
        runtime_generation,
        volume_name,
        volume_uid,
        kind,
        cpu_limit_cores,
        memory_limit_bytes,
        valid_from,
        valid_until,
        observed_at,
        proof_version,
        proof_status,
    } = binding;
    DiagnosticBinding {
        id,
        deployment,
        cluster,
        namespace,
        native_sandbox_uid,
        claim_uid,
        sandbox_id,
        owner_subject,
        pod_name: pod_name.as_ref(),
        pod_uid: pod_uid.as_ref(),
        runtime_container_id: runtime_container_id.as_ref(),
        restart_count: *restart_count,
        runtime_generation: *runtime_generation,
        volume_name,
        volume_uid,
        compute: matches!(kind, BindingKind::Compute),
        cpu_limit: cpu_limit_cores.map(f64::to_bits),
        memory_limit: memory_limit_bytes.map(f64::to_bits),
        schema_version: *schema_version,
        revision: *revision,
        valid_until: *valid_until,
        proof_version: *proof_version,
        verified: matches!(proof_status, ProofStatus::Verified),
        valid_from: *valid_from,
        observed_at: *observed_at,
    }
}

// formal: core — Apply only the proved start to the incoming BSON record. | diagnostic_identity::diagnostic_start
pub(super) fn diagnostic_continuity(retained: Option<&Binding>, candidate: &mut Binding) {
    let start = diagnostic_start(
        retained.map(diagnostic_binding).as_ref(),
        &diagnostic_binding(candidate),
    );
    candidate.valid_from = start;
}

// formal: core — Apply the proved freshness result to the BSON infrastructure record. | diagnostic_freshness::infrastructure_read
pub(super) fn diagnostic_infrastructure(
    retained: Option<Infrastructure>,
    at: u64,
) -> Infrastructure {
    let read = infrastructure_read(retained.as_ref().map(|value| value.observed_at), at);
    match (read, retained) {
        (InfrastructureRead::Retain, Some(value)) => value,
        (InfrastructureRead::Stale, Some(mut value)) => {
            value.state = "stale".into();
            value
        }
        _ => Infrastructure {
            state: "source_unavailable".into(),
            ..Default::default()
        },
    }
}
