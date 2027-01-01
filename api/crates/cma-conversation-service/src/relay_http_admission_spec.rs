verus! {

pub open spec fn relay_reject_missing_agent_rule(private: bool, proof: bool, result: bool) -> bool {
    result <==> !(!private && !proof)
}

pub open spec fn relay_ingress_rule(
    private: bool, proof: bool, stop: bool, settings: bool, owner: bool, result: RelayIngress,
) -> bool {
    let direct = !private && !proof;
    match result {
        RelayIngress::LocalStop => direct && stop,
        RelayIngress::PublicHandler => direct && !stop && !settings && !owner,
        RelayIngress::AuthenticatedRoute => !direct || (!stop && (settings || owner)),
    }
}

pub open spec fn relay_write_handoff_rule(
    enabled: bool, private: bool, method: &str, suffix: Option<&str>, result: bool,
) -> bool {
    result <==> enabled && !private && method@ == "POST"@ && (suffix matches Some(name) && name@ == "files"@)
}

pub open spec fn relay_browser_proof_rule(
    settings: bool, method: &str, operation: Option<&str>, signed: bool, result: bool,
) -> bool {
    let models = operation matches Some(op) && op@ == "models"@;
    result <==> !signed || settings || (models && method@ == "GET"@)
}

pub open spec fn relay_public_access_rule(
    private: bool, cancellation: bool, conditional: bool, signed: bool, result: PublicAccessPlan,
) -> bool {
    let public = !private && !cancellation;
    match result {
        PublicAccessPlan::Skip => !public,
        PublicAccessPlan::Authorize => public && (signed || !conditional),
        PublicAccessPlan::CaptureWrite => public && conditional && !signed,
    }
}

pub open spec fn relay_file_owner_rule(
    ready: bool, current: Option<bool>, accepted: Option<bool>, result: FileOwnerPlan,
) -> bool {
    match result {
        FileOwnerPlan::ReadCurrent => ready && current is None,
        FileOwnerPlan::CheckStore => ready && current == Some(true) && accepted is None,
        FileOwnerPlan::Use => ready && current == Some(true) && accepted == Some(true),
        FileOwnerPlan::Refuse => !ready || current == Some(false) || (current == Some(true) && accepted == Some(false)),
    }
}

pub open spec fn relay_control_allowed_rule(method: &str, enabled: bool, result: bool) -> bool {
    result <==> !(method@ == "HEAD"@ && !enabled)
}

pub open spec fn relay_local_environment_rule(method: &str, operation: Option<&str>, result: bool) -> bool {
    result <==> method@ == "GET"@ && (operation matches Some(op) && op@ == "environment"@)
}

pub open spec fn relay_keep_body_rule<Frame, Error>(frame: &Result<Frame, Error>, result: bool) -> bool {
    result <==> frame is Ok
}

pub open spec fn relay_public_needs_owner_rule(
    method: &str, operation: Option<(&str, Option<&str>)>, result: bool,
) -> bool {
    let permitted = set![
        "recover-worktree"@, "skills"@, "models"@, "environment"@, "attachments"@, "browser"@,
    ];
    let matched = match operation {
        Some((name, None)) => permitted.contains(name@) || name@ == "files"@
            || (name@ == "preferences"@ && method@ == "PATCH"@),
        Some((name, Some(tail))) => name@ == "files"@ || (name@ == "browser"@ && tail@ == "control"@),
        None => false,
    };
    result <==> method@ != "OPTIONS"@ && matched
}


pub open spec fn relay_settings_deadline_rule(settings: bool, local: bool, result: bool) -> bool {
    result <==> settings && !local
}

pub open spec fn relay_handoff_drain_rule(
    reports_write: bool, reports_read: bool, writer: Option<bool>, reader: Option<bool>, result: DrainRead,
) -> bool {
    let writer_passes = !reports_write || writer == Some(false);
    match result {
        DrainRead::ObserveWriter => reports_write && writer is None,
        DrainRead::RefuseWriter => reports_write && writer == Some(true),
        DrainRead::ObserveReader => writer_passes && reports_read && reader is None,
        DrainRead::RefuseReader => writer_passes && reports_read && reader == Some(true),
        DrainRead::Continue => writer_passes && (!reports_read || reader == Some(false)),
    }
}

pub open spec fn relay_write_report_rule(
    file: bool, settings: bool, file_proof: bool, settings_proof: Option<bool>, result: WriteReport,
) -> bool {
    let file_report = file && file_proof;
    match result {
        WriteReport::Report => file_report || (settings && settings_proof == Some(true)),
        WriteReport::ObserveSettings => !file_report && settings && settings_proof is None,
        WriteReport::None => !file_report && (!settings || settings_proof == Some(false)),
    }
}

pub open spec fn relay_peer_refusal_rule(
    reports_write: bool, reports_read: bool, owner_lost: bool, read_changed: bool,
    not_ready: bool, draining: Option<bool>, result: PeerRefusalPlan,
) -> bool {
    let write = reports_write && owner_lost;
    let changed = reports_read && read_changed;
    let check = reports_read && !read_changed && not_ready;
    match result {
        PeerRefusalPlan::WriteReceipt => write,
        PeerRefusalPlan::ReadReceipt => !write && (changed || (check && draining == Some(true))),
        PeerRefusalPlan::CheckDraining => !write && check && draining is None,
        PeerRefusalPlan::Ordinary => !write && !changed && (!check || draining == Some(false)),
    }
}

pub open spec fn relay_typed_peer_refusal_rule(
    reports_write: bool, reports_read: bool, reason: PeerRefusalEvidence,
    draining: Option<bool>, result: PeerRefusalPlan,
) -> bool {
    let (write_change, read_change, ready_failure) = match reason {
        PeerRefusalEvidence::SignedTokenMismatch => (true, true, false),
        PeerRefusalEvidence::OwnerResolution(refusal) => match refusal {
            Refusal::OwnerMissing | Refusal::OwnerMemberUnavailable => (true, true, false),
            Refusal::AuthorityChanged(check) => (true,
                check == AuthorityCheck::LeaseDeadline || check == AuthorityCheck::LocalAuthorityUnavailable
                    || check == AuthorityCheck::ResolvedAuthorityCurrent || check == AuthorityCheck::ResolvedOwnerToken,
                false),
            Refusal::CoordinatorNotReady => (false, false, true),
            _ => (false, false, false),
        },
    };
    relay_peer_refusal_rule(reports_write, reports_read, write_change, read_change, ready_failure, draining, result)
}


pub open spec fn relay_entry_rule(
    private: bool, proof: bool, settings: bool, stop: Option<bool>,
    owner: Option<bool>, subject: Option<bool>, next: RelayEntry,
) -> bool {
    let direct = !private && !proof;
    let local_stop = direct && stop == Some(true);
    let ordinary = direct && stop == Some(false) && !settings;
    let routed = !direct || (stop == Some(false) && (settings || owner == Some(true)));
    match next {
        RelayEntry::ObserveStop => direct && stop is None,
        RelayEntry::ObserveOwner => ordinary && owner is None,
        RelayEntry::ObserveSubject => (local_stop || (routed && !private)) && subject is None,
        RelayEntry::LocalHandler => (local_stop && subject == Some(false)) || (ordinary && owner == Some(false)),
        RelayEntry::LocalControl => local_stop && subject == Some(true),
        RelayEntry::RouteOwner => routed && (private || subject == Some(true)),
        RelayEntry::RejectSubject => routed && !private && subject == Some(false),
    }
}


pub open spec fn relay_handoff_observation_rule(
    eligible_route: bool, observed: Option<bool>, result: HandoffObservation,
) -> bool {
    match result {
        HandoffObservation::Observe => eligible_route && observed is None,
        HandoffObservation::Qualify => eligible_route && observed == Some(true),
        HandoffObservation::Skip => !eligible_route || observed == Some(false),
    }
}


pub open spec fn relay_cancellation_entry_rule<Agent>(
    agent: Option<Agent>, proof: bool, result: CancellationEntry<Agent>,
) -> bool {
    match result {
        CancellationEntry::Local(selected) => !proof && agent == Some(selected),
        CancellationEntry::Route(selected) => selected == agent && (proof || agent is None),
    }
}

pub open spec fn relay_local_read_after_refusal_rule(file_read: bool, body: usize, refusal: Refusal, result: bool) -> bool {
    let qualifies = match refusal {
        Refusal::OwnerMissing | Refusal::OwnerMemberUnavailable => true,
        Refusal::AuthorityChanged(check) => check == AuthorityCheck::LeaseDeadline
            || check == AuthorityCheck::LocalAuthorityUnavailable
            || check == AuthorityCheck::ResolvedAuthorityCurrent
            || check == AuthorityCheck::ResolvedOwnerToken,
        _ => false,
    };
    result <==> file_read && body == 0 && qualifies
}

}
