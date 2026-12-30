#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_checks_spec.rs");

/// A stored document's envelope names the same request as its payload.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures request_envelope_identity(envelope_id, record_id, matches)))]
pub fn envelope_matches(envelope_id: Option<&str>, record_id: &str) -> bool {
    match envelope_id {
        Some(id) => id == record_id,
        None => false,
    }
}

/// A retained connection binding refers to the request's Sandbox and scope.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures connection_binding_identity(request_sandbox, expected_revision, connection_present, binding, matches)))]
pub fn binding_matches(
    request_sandbox: &str,
    expected_revision: Option<u64>,
    connection_present: bool,
    binding: Option<(&str, u64)>,
) -> bool {
    match binding {
        None => true,
        Some((sandbox, revision)) => {
            connection_present && sandbox == request_sandbox && expected_revision == Some(revision)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HotRuntimeEvidence {
    pub next_authority: u64,
    pub provision_generation: Option<u64>,
    pub delivered_runtime_matches_or_absent: bool,
}

/// Hot grants and pause/revive grants keep different forms of runtime custody.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_custody_matches(phase, fence, pause, revive, grant, hot, valid)))]
pub fn runtime_custody_is_valid(
    phase: super::AgentAccessPhase,
    fence: Option<u64>,
    pause: bool,
    revive: bool,
    grant: bool,
    hot: Option<HotRuntimeEvidence>,
) -> bool {
    use super::AgentAccessPhase::*;

    match hot {
        None => {
            !matches!(phase, Updating)
                && match fence {
                    None => true,
                    Some(value) => value > 0 && revive,
                }
        }
        Some(hot) => {
            matches!(phase, Updating | Notifying | Succeeded | Failed)
                && !pause
                && !revive
                && grant
                && hot.next_authority > 0
                && hot.provision_generation.is_some()
                && hot.delivered_runtime_matches_or_absent
        }
    }
}
