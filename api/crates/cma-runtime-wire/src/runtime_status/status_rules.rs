use super::validate_status_request;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StatusEvidence<'a> {
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
    pub boot_id: &'a str,
    pub installation_ready: bool,
    pub credential_ready: bool,
    pub restore_pending: bool,
    pub agent_processes: u16,
}

// Rule — Borrow the three original identity strings and preserve every status field.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures status_evidence_projection(identity, state, evidence)))]
pub fn project_evidence<'a>(
    identity: (&'a String, u64, &'a String, &'a String),
    state: (bool, bool, bool, u16),
) -> StatusEvidence<'a> {
    let (sandbox_id, generation, home_identity, boot_id) = identity;
    let (installation_ready, credential_ready, restore_pending, agent_processes) = state;
    StatusEvidence {
        sandbox_id: sandbox_id.as_str(),
        generation,
        home_identity: home_identity.as_str(),
        boot_id: boot_id.as_str(),
        installation_ready,
        credential_ready,
        restore_pending,
        agent_processes,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusRefusal {
    InvalidRequest,
    InvalidObservation,
    Unready,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReadyIdentity<'a> {
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
    pub boot_id: &'a str,
}

/// Check the original request before binding the observed status to it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures runtime_status_agreement_rule(sandbox_id, generation, home_identity, evidence, result),
))]
pub fn validate_observation(
    sandbox_id: &str,
    generation: u64,
    home_identity: &str,
    evidence: StatusEvidence<'_>,
) -> Result<(), StatusRefusal> {
    if validate_status_request(sandbox_id, generation, home_identity).is_err() {
        return Err(StatusRefusal::InvalidRequest);
    }
    if evidence.sandbox_id != sandbox_id
        || evidence.generation != generation
        || evidence.home_identity != home_identity
        || !crate::runtime_ledger_maintenance::lower_hex(evidence.boot_id, 32)
        || (evidence.installation_ready && evidence.restore_pending)
        || (evidence.credential_ready && !evidence.installation_ready && !evidence.restore_pending)
        || (evidence.agent_processes != 0 && !evidence.installation_ready)
        || evidence.agent_processes > 16
    {
        return Err(StatusRefusal::InvalidObservation);
    }
    Ok(())
}

/// A status must prove its own identity and be ready before it yields a process identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures runtime_status_readiness_rule(evidence, result),
))]
pub fn ready_identity(evidence: StatusEvidence<'_>) -> Result<ReadyIdentity<'_>, StatusRefusal> {
    validate_observation(
        evidence.sandbox_id,
        evidence.generation,
        evidence.home_identity,
        evidence,
    )?;
    if !evidence.installation_ready || !evidence.credential_ready || evidence.restore_pending {
        return Err(StatusRefusal::Unready);
    }
    Ok(ReadyIdentity {
        sandbox_id: evidence.sandbox_id,
        generation: evidence.generation,
        home_identity: evidence.home_identity,
        boot_id: evidence.boot_id,
    })
}

/// Preserve the original rejection and availability messages.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures runtime_status_refusal_rule(refusal, result),
))]
pub fn refusal_message(refusal: StatusRefusal) -> (bool, &'static str) {
    match refusal {
        StatusRefusal::InvalidRequest => (false, "runtime status identity is invalid"),
        StatusRefusal::InvalidObservation => (
            false,
            "runtime status does not prove the requested identity",
        ),
        StatusRefusal::Unready => (true, "agent_process_restart_runtime_unready"),
    }
}
