//! Routing decisions made before public or peer relay effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_http_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPath {
    Public,
    PrivateControl,
    PrivateLive,
}

// Rule — An internal control path has its own prefix; other internal paths use the live prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_agent_path_rule(private, control, result)))]
pub fn relay_agent_path(private: bool, control: bool) -> AgentPath {
    match (private, control) {
        (true, true) => AgentPath::PrivateControl,
        (true, false) => AgentPath::PrivateLive,
        (false, _) => AgentPath::Public,
    }
}

// Rule — The Agent segment is one to 256 ASCII letters, digits, underscores or hyphens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_agent_segment_rule(segment@, result)))]
pub fn relay_agent_segment(segment: &[u8]) -> bool {
    if segment.is_empty() || segment.len() > 256 {
        return false;
    }
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= segment.len(),
            1 <= segment.len() <= 256,
            forall |i: int| 0 <= i < offset ==> relay_agent_byte(#[trigger] segment@[i]),
        decreases segment.len() - offset
    ))]
    while offset < segment.len() {
        let byte = segment[offset];
        if !((b'a' <= byte && byte <= b'z')
            || (b'A' <= byte && byte <= b'Z')
            || (b'0' <= byte && byte <= b'9')
            || byte == b'_'
            || byte == b'-')
        {
            return false;
        }
        offset += 1;
    }
    true
}

// Rule — Only PATCH of the exact settings suffix with a nonempty Agent segment is a settings update.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_settings_path_rule(method, agent, suffix, result)))]
pub fn relay_settings_path(method: &str, agent: &str, suffix: &str) -> bool {
    method == "PATCH" && !agent.is_empty() && suffix == "settings"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerProofPlan<Proof> {
    Verify(Proof),
    Missing,
    Continue,
}

// Rule — An already-verified file owner wins. Otherwise an internal request requires its exact proof.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_peer_proof_rule(file_owner, private, proof, result)))]
pub fn relay_peer_proof<Proof>(
    file_owner: bool,
    private: bool,
    proof: Option<Proof>,
) -> PeerProofPlan<Proof> {
    if file_owner {
        return PeerProofPlan::Continue;
    }
    match proof {
        Some(raw) => PeerProofPlan::Verify(raw),
        None if private => PeerProofPlan::Missing,
        None => PeerProofPlan::Continue,
    }
}

// Rule — A peer, private or projected-owner request uses the existing internal capacity pool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_internal_pool_rule(private, peer, file_owner, result)))]
pub fn relay_internal_pool(private: bool, peer: bool, file_owner: bool) -> bool {
    private || peer || file_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayAvailability {
    Ready,
    CheckDraining,
    CheckReady,
    DrainingPeer,
    Refuse,
}

// Rule — Read draining only for a signed handoff, then check coordinator readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_availability_rule(read, write, settings, proof, draining, ready, result)))]
pub fn relay_availability(
    read: bool,
    write: bool,
    settings: bool,
    proof: bool,
    draining: Option<bool>,
    ready: Option<bool>,
) -> RelayAvailability {
    let draining = if proof && (read || write || settings) {
        match draining {
            None => return RelayAvailability::CheckDraining,
            Some(draining) => draining,
        }
    } else {
        false
    };
    match ready {
        None => RelayAvailability::CheckReady,
        Some(true) => RelayAvailability::Ready,
        Some(false) if draining => RelayAvailability::DrainingPeer,
        Some(false) => RelayAvailability::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerDispatch {
    Local,
    RefuseSettings,
    RefusePeer,
    Forward,
}

// Rule — Local authority wins. A local-settings or private arrival cannot take the public forward path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_owner_dispatch_rule(owner, local, settings_local, private, result)))]
pub fn relay_owner_dispatch(
    owner: &str,
    local: &str,
    settings_local: bool,
    private: bool,
) -> OwnerDispatch {
    if owner == local {
        OwnerDispatch::Local
    } else if settings_local {
        OwnerDispatch::RefuseSettings
    } else if private {
        OwnerDispatch::RefusePeer
    } else {
        OwnerDispatch::Forward
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Failure {
    Signature,
    Connect,
    Transport,
    WriteNotEntered,
}

// Rule — Only the transport's authenticated write non-entry permits a write replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_write_not_entered_rule(forwarded, result)))]
pub fn relay_write_not_entered<T>(forwarded: &Result<T, Failure>) -> bool {
    matches!(forwarded, Err(Failure::WriteNotEntered))
}

// Rule — Only the original forwarded settings request can retry once after an authenticated non-entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_retarget_rule(settings_deadline, peer, already_retargeted, forwarded, result)))]
pub fn relay_retarget<T>(
    settings_deadline: bool,
    peer: bool,
    already_retargeted: bool,
    forwarded: &Result<T, Failure>,
) -> bool {
    settings_deadline && !peer && !already_retargeted && relay_write_not_entered(forwarded)
}

// Rule — After authenticated non-entry, replacement must be strictly newer than the original owner epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_newer_owner_rule(original, observed, result)))]
pub fn relay_newer_owner(original: u64, observed: u64) -> bool {
    observed > original
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayBodyClass {
    Attachment,
    File,
    Ordinary,
}

// Rule — Select the limits from the original attachment and files suffixes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_body_class_rule(suffix, result)))]
pub fn relay_body_class(suffix: Option<&str>) -> RelayBodyClass {
    match suffix {
        Some(name) if name == "attachments" => RelayBodyClass::Attachment,
        Some(name) if name == "files" => RelayBodyClass::File,
        _ => RelayBodyClass::Ordinary,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RelayOwnerToken<'a> {
    pub agent: &'a str,
    pub instance: &'a str,
    pub epoch: u64,
    pub protocol: u32,
}

// Rule — Require the exact signed owner. Only a legacy control hop may use an epoch-zero token for the same instance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_signed_owner_rule(expected, current, route, result)))]
pub fn relay_signed_owner(
    expected: RelayOwnerToken<'_>,
    current: RelayOwnerToken<'_>,
    route: AgentPath,
) -> bool {
    (expected.agent == current.agent
        && expected.instance == current.instance
        && expected.epoch == current.epoch
        && expected.protocol == current.protocol)
        || (expected.epoch == 0
            && matches!(route, AgentPath::PrivateControl)
            && expected.instance == current.instance)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnavailableOwnerRoute {
    RetainedSkill,
    Local,
    Refuse,
}

// Rule — Only read-only skill and model calls or the original File route may use local fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_missing_owner_rule(method, operation, result)))]
pub fn relay_missing_owner(
    method: &str,
    operation: Option<(&str, Option<&str>)>,
) -> UnavailableOwnerRoute {
    let read = method == "GET" || method == "HEAD";
    match operation {
        Some((op, None)) if read && op == "skills" => UnavailableOwnerRoute::RetainedSkill,
        Some((op, None)) if read && op == "models" => UnavailableOwnerRoute::Local,
        Some((op, _)) if op == "files" => UnavailableOwnerRoute::Local,
        _ => UnavailableOwnerRoute::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsHop {
    Usual,
    Local,
    RefusePeer,
}

// Rule — A local-settings rollout keeps native local routing and refuses a signed arrival.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_settings_hop_rule(settings, routing, proof, result)))]
pub fn relay_settings_hop(settings: bool, routing: bool, proof: bool) -> SettingsHop {
    if !settings || routing {
        SettingsHop::Usual
    } else if proof {
        SettingsHop::RefusePeer
    } else {
        SettingsHop::Local
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayRecovery {
    RetainedWrite,
    TryRead,
    Finish,
}

// Rule — A verified non-entry can use only the retained write target. Otherwise only reads try read recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_recovery_rule(forwarded, write_target, file_read, result)))]
pub fn relay_recovery<T>(
    forwarded: &Result<T, Failure>,
    write_target: bool,
    file_read: bool,
) -> RelayRecovery {
    if relay_write_not_entered(forwarded) && write_target {
        RelayRecovery::RetainedWrite
    } else if file_read {
        RelayRecovery::TryRead
    } else {
        RelayRecovery::Finish
    }
}

// Rule — A file-read fallback on owner change is allowed only for an empty request body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_local_read_rule(file_read, body, owner_changed, result)))]
pub fn relay_local_read(file_read: bool, body: usize, owner_changed: bool) -> bool {
    file_read && body == 0 && owner_changed
}
