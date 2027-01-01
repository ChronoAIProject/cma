//! Public admission and custody checks around the relay's native effects.

use crate::relay_diagnostics::{AuthorityCheck, Refusal};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_http_admission_spec.rs");

// Rule — An Agent path miss refuses private requests and signed arrivals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_reject_missing_agent_rule(private, proof, result)))]
pub fn relay_reject_missing_agent(private: bool, proof: bool) -> bool {
    private || proof
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayIngress {
    LocalStop,
    PublicHandler,
    AuthenticatedRoute,
}

// Rule — Direct local Stop wins. An ordinary request with no owner route uses the handler.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_ingress_rule(private, proof, stop, settings, owner, result)))]
pub fn relay_ingress(
    private: bool,
    proof: bool,
    stop: bool,
    settings: bool,
    owner: bool,
) -> RelayIngress {
    if private || proof {
        RelayIngress::AuthenticatedRoute
    } else if stop {
        RelayIngress::LocalStop
    } else if settings || owner {
        RelayIngress::AuthenticatedRoute
    } else {
        RelayIngress::PublicHandler
    }
}

// Rule — A conditional File write handoff is only enabled on the original public POST suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_write_handoff_rule(enabled, private, method, suffix, result)))]
pub fn relay_write_handoff(
    enabled: bool,
    private: bool,
    method: &str,
    suffix: Option<&str>,
) -> bool {
    if !enabled || private || method != "POST" {
        return false;
    }
    match suffix {
        Some(op) => op == "files",
        None => false,
    }
}

// Rule — Keep browser proof on ordinary requests and the original settings and model routes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_browser_proof_rule(settings, method, operation, signed, result)))]
pub fn relay_browser_proof(
    settings: bool,
    method: &str,
    operation: Option<&str>,
    signed: bool,
) -> bool {
    if settings || !signed {
        return true;
    }
    match operation {
        Some(op) => method == "GET" && op == "models",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicAccessPlan {
    Skip,
    Authorize,
    CaptureWrite,
}

// Rule — Authorize only public non-cancellation operations. Capture a write target only for its unsigned conditional edit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_public_access_rule(private, cancellation, conditional, signed, result)))]
pub fn relay_public_access(
    private: bool,
    cancellation: bool,
    conditional: bool,
    signed: bool,
) -> PublicAccessPlan {
    if private || cancellation {
        PublicAccessPlan::Skip
    } else if conditional && !signed {
        PublicAccessPlan::CaptureWrite
    } else {
        PublicAccessPlan::Authorize
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileOwnerPlan {
    ReadCurrent,
    CheckStore,
    Refuse,
    Use,
}

// Rule — Only a ready coordinator may check owner currency. Only a current owner reaches the Store check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_file_owner_rule(ready, current, accepted, result)))]
pub fn relay_file_owner(
    ready: bool,
    current: Option<bool>,
    accepted: Option<bool>,
) -> FileOwnerPlan {
    if !ready {
        return FileOwnerPlan::Refuse;
    }
    match current {
        None => FileOwnerPlan::ReadCurrent,
        Some(false) => FileOwnerPlan::Refuse,
        Some(true) => match accepted {
            None => FileOwnerPlan::CheckStore,
            Some(true) => FileOwnerPlan::Use,
            Some(false) => FileOwnerPlan::Refuse,
        },
    }
}

// Rule — A private peer's HEAD control requires the existing settings owner routing flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_control_allowed_rule(method, enabled, result)))]
pub fn relay_control_allowed(method: &str, enabled: bool) -> bool {
    method != "HEAD" || enabled
}

// Rule — An unsigned environment GET uses the authorized local Sandbox view.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_local_environment_rule(method, operation, result)))]
pub fn relay_local_environment(method: &str, operation: Option<&str>) -> bool {
    match operation {
        Some(op) => method == "GET" && op == "environment",
        None => false,
    }
}

// Rule — Keep the relay permit only after a successful frame. The original error ends the body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_keep_body_rule(frame, result)))]
pub fn relay_keep_body<Frame, Error>(frame: &Result<Frame, Error>) -> bool {
    matches!(frame, Ok(_))
}

// Rule — The original owner routes exclude OPTIONS and keep preferences PATCH-only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_public_needs_owner_rule(method, operation, result)))]
pub fn relay_public_needs_owner(method: &str, operation: Option<(&str, Option<&str>)>) -> bool {
    if method == "OPTIONS" {
        return false;
    }
    let Some((name, nested)) = operation else {
        return false;
    };
    // The File root and every retained File subpath use the same owner.
    if name == "files" {
        return true;
    }
    match nested {
        Some(tail) => name == "browser" && tail == "control",
        None => {
            name == "recover-worktree"
                || name == "skills"
                || name == "models"
                || name == "environment"
                || name == "attachments"
                || name == "browser"
                || (name == "preferences" && method == "PATCH")
        }
    }
}

// Rule — Only a settings request that can route away from the local replica receives a forwarding deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_settings_deadline_rule(settings, local, result)))]
pub fn relay_settings_deadline(settings: bool, local: bool) -> bool {
    settings && !local
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainRead {
    ObserveWriter,
    ObserveReader,
    RefuseWriter,
    RefuseReader,
    Continue,
}

// Rule — Observe a reporting writer first. Observe a reporting reader only if the writer did not refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_handoff_drain_rule(reports_write, reports_read, writer, reader, result)))]
pub fn relay_handoff_drain(
    reports_write: bool,
    reports_read: bool,
    writer: Option<bool>,
    reader: Option<bool>,
) -> DrainRead {
    if reports_write {
        match writer {
            None => return DrainRead::ObserveWriter,
            Some(true) => return DrainRead::RefuseWriter,
            Some(false) => {}
        }
    }
    if reports_read {
        match reader {
            None => return DrainRead::ObserveReader,
            Some(true) => return DrainRead::RefuseReader,
            Some(false) => {}
        }
    }
    DrainRead::Continue
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteReport {
    Report,
    ObserveSettings,
    None,
}

// Rule — File proof wins. Read settings proof only for a settings route without a File receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_write_report_rule(file, settings, file_proof, settings_proof, result)))]
pub fn relay_write_report(
    file: bool,
    settings: bool,
    file_proof: bool,
    settings_proof: Option<bool>,
) -> WriteReport {
    if file && file_proof {
        WriteReport::Report
    } else if settings {
        match settings_proof {
            None => WriteReport::ObserveSettings,
            Some(true) => WriteReport::Report,
            Some(false) => WriteReport::None,
        }
    } else {
        WriteReport::None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerRefusalPlan {
    WriteReceipt,
    ReadReceipt,
    CheckDraining,
    Ordinary,
}

// Rule — For admitted handoffs prefer the write receipt, then owner-change read receipt, then a reached draining read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_peer_refusal_rule(reports_write, reports_read, owner_lost, read_changed, not_ready, draining, result)))]
pub fn relay_peer_refusal(
    reports_write: bool,
    reports_read: bool,
    owner_lost: bool,
    read_changed: bool,
    not_ready: bool,
    draining: Option<bool>,
) -> PeerRefusalPlan {
    if reports_write && owner_lost {
        return PeerRefusalPlan::WriteReceipt;
    }
    if reports_read {
        if read_changed {
            return PeerRefusalPlan::ReadReceipt;
        }
        if not_ready {
            match draining {
                None => return PeerRefusalPlan::CheckDraining,
                Some(true) => return PeerRefusalPlan::ReadReceipt,
                Some(false) => {}
            }
        }
    }
    PeerRefusalPlan::Ordinary
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PeerRefusalEvidence {
    OwnerResolution(Refusal),
    SignedTokenMismatch,
}

// Rule — A signed owner mismatch may report either handoff, while an owner lookup refusal must match its receipt's narrower evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_typed_peer_refusal_rule(reports_write, reports_read, reason, draining, result)))]
pub fn relay_typed_peer_refusal(
    reports_write: bool,
    reports_read: bool,
    reason: PeerRefusalEvidence,
    draining: Option<bool>,
) -> PeerRefusalPlan {
    let (owner_lost, read_changed, not_ready) = match reason {
        PeerRefusalEvidence::SignedTokenMismatch => (true, true, false),
        PeerRefusalEvidence::OwnerResolution(refusal) => (
            matches!(refusal, Refusal::OwnerMissing | Refusal::OwnerMemberUnavailable | Refusal::AuthorityChanged(_)),
            matches!(refusal,
                Refusal::OwnerMissing | Refusal::OwnerMemberUnavailable
                | Refusal::AuthorityChanged(AuthorityCheck::LeaseDeadline | AuthorityCheck::LocalAuthorityUnavailable
                    | AuthorityCheck::ResolvedAuthorityCurrent | AuthorityCheck::ResolvedOwnerToken)),
            matches!(refusal, Refusal::CoordinatorNotReady),
        ),
    };
    relay_peer_refusal(reports_write, reports_read, owner_lost, read_changed, not_ready, draining)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayEntry {
    ObserveStop,
    ObserveOwner,
    ObserveSubject,
    LocalHandler,
    LocalControl,
    RouteOwner,
    RejectSubject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures relay_entry_rule(private, proof, settings, stop, owner, subject, next)))]
pub fn relay_entry(
    private: bool,
    proof: bool,
    settings: bool,
    stop: Option<bool>,
    owner: Option<bool>,
    subject: Option<bool>,
) -> RelayEntry {
    if !private && !proof {
        match stop {
            None => return RelayEntry::ObserveStop,
            Some(true) => return match subject {
                None => RelayEntry::ObserveSubject,
                Some(true) => RelayEntry::LocalControl,
                Some(false) => RelayEntry::LocalHandler,
            },
            Some(false) => {}
        }
        if !settings {
            match owner {
                None => return RelayEntry::ObserveOwner,
                Some(false) => return RelayEntry::LocalHandler,
                Some(true) => {}
            }
        }
    }
    if private {
        return RelayEntry::RouteOwner;
    }
    match subject {
        None => RelayEntry::ObserveSubject,
        Some(true) => RelayEntry::RouteOwner,
        Some(false) => RelayEntry::RejectSubject,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoffObservation {
    Observe,
    Qualify,
    Skip,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_handoff_observation_rule(eligible_route, observed, result)))]
pub fn relay_handoff_observation(
    eligible_route: bool,
    observed: Option<bool>,
) -> HandoffObservation {
    match (eligible_route, observed) {
        (true, None) => HandoffObservation::Observe,
        (true, Some(true)) => HandoffObservation::Qualify,
        _ => HandoffObservation::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CancellationEntry<Agent> {
    Local(Agent),
    Route(Option<Agent>),
}

// Rule — Only a cancellation without a peer proof may take the immediate local path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_cancellation_entry_rule(agent, proof, result)))]
pub fn relay_cancellation_entry<Agent>(agent: Option<Agent>, proof: bool) -> CancellationEntry<Agent> {
    match (agent, proof) {
        (Some(agent), false) => CancellationEntry::Local(agent),
        (agent, _) => CancellationEntry::Route(agent),
    }
}


// Rule — Only an empty File read can recover locally after a qualifying typed owner loss.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_local_read_after_refusal_rule(file_read, body, refusal, result)))]
pub fn relay_local_read_after_refusal(file_read: bool, body: usize, refusal: Refusal) -> bool {
    let changed = matches!(
        refusal,
        Refusal::OwnerMissing | Refusal::OwnerMemberUnavailable
            | Refusal::AuthorityChanged(
                AuthorityCheck::LeaseDeadline | AuthorityCheck::LocalAuthorityUnavailable
                    | AuthorityCheck::ResolvedAuthorityCurrent | AuthorityCheck::ResolvedOwnerToken
            )
    );
    crate::relay_http_rules::relay_local_read(file_read, body, changed)
}
