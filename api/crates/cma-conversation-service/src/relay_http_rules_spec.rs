verus! {

pub open spec fn relay_agent_path_rule(private: bool, control: bool, result: AgentPath) -> bool {
    match result {
        AgentPath::Public => !private,
        AgentPath::PrivateControl => private && control,
        AgentPath::PrivateLive => private && !control,
    }
}

pub open spec fn relay_agent_byte(byte: u8) -> bool {
    97 <= byte <= 122 || 65 <= byte <= 90 || 48 <= byte <= 57 || byte == 95 || byte == 45
}

pub open spec fn relay_agent_segment_rule(segment: Seq<u8>, result: bool) -> bool {
    result <==> 1 <= segment.len() <= 256
        && (forall |i: int| 0 <= i < segment.len() ==> relay_agent_byte(#[trigger] segment[i]))
}

pub open spec fn relay_settings_path_rule(method: &str, agent: &str, suffix: &str, result: bool) -> bool {
    result <==> method@ == "PATCH"@ && agent@.len() > 0 && suffix@ == "settings"@
}

pub open spec fn relay_peer_proof_rule<Proof>(
    file_owner: bool, private: bool, proof: Option<Proof>, result: PeerProofPlan<Proof>,
) -> bool {
    match result {
        PeerProofPlan::Verify(raw) => !file_owner && proof == Some(raw),
        PeerProofPlan::Missing => !file_owner && private && proof is None,
        PeerProofPlan::Continue => file_owner || (!private && proof is None),
    }
}

pub open spec fn relay_internal_pool_rule(private: bool, peer: bool, file_owner: bool, result: bool) -> bool {
    result <==> !(!private && !peer && !file_owner)
}

pub open spec fn relay_availability_rule(
    read: bool, write: bool, settings: bool, proof: bool, draining: Option<bool>, ready: Option<bool>,
    result: RelayAvailability,
) -> bool {
    let handoff = proof && (read || write || settings);
    let draining_reached = !handoff || draining is Some;
    let draining_peer = handoff && draining == Some(true);
    match result {
        RelayAvailability::CheckDraining => !draining_reached,
        RelayAvailability::CheckReady => draining_reached && ready is None,
        RelayAvailability::Ready => draining_reached && ready == Some(true),
        RelayAvailability::DrainingPeer => draining_reached && ready == Some(false) && draining_peer,
        RelayAvailability::Refuse => draining_reached && ready == Some(false) && !draining_peer,
    }
}

pub open spec fn relay_owner_dispatch_rule(
    owner: &str, local: &str, settings_local: bool, private: bool, result: OwnerDispatch,
) -> bool {
    let remote = owner@ != local@;
    match result {
        OwnerDispatch::Local => !remote,
        OwnerDispatch::RefuseSettings => remote && settings_local,
        OwnerDispatch::RefusePeer => remote && !settings_local && private,
        OwnerDispatch::Forward => remote && !settings_local && !private,
    }
}

pub open spec fn relay_write_not_entered_rule<T>(forwarded: &Result<T, Failure>, result: bool) -> bool {
    result <==> matches!(*forwarded, Err(Failure::WriteNotEntered))
}

pub open spec fn relay_retarget_rule<T>(
    settings_deadline: bool, peer: bool, already_retargeted: bool, forwarded: &Result<T, Failure>,
    result: bool,
) -> bool {
    result <==> settings_deadline && relay_write_not_entered_rule(forwarded, true) && !(peer || already_retargeted)
}

pub open spec fn relay_newer_owner_rule(original: u64, observed: u64, result: bool) -> bool {
    result <==> original < observed
}

pub open spec fn relay_body_class_rule(suffix: Option<&str>, result: RelayBodyClass) -> bool {
    let attachment = suffix matches Some(name) && name@ == "attachments"@;
    let files = suffix matches Some(name) && name@ == "files"@;
    match result {
        RelayBodyClass::Attachment => attachment,
        RelayBodyClass::File => files,
        RelayBodyClass::Ordinary => !attachment && !files,
    }
}

pub open spec fn relay_token_values(token: RelayOwnerToken<'_>) -> (Seq<char>, Seq<char>, u64, u32) {
    (token.agent@, token.instance@, token.epoch, token.protocol)
}

pub open spec fn relay_signed_owner_rule(
    expected: RelayOwnerToken<'_>, current: RelayOwnerToken<'_>, route: AgentPath, result: bool,
) -> bool {
    result <==> relay_token_values(expected) == relay_token_values(current)
        || (route is PrivateControl && expected.epoch == 0 && expected.instance@ == current.instance@)
}

pub open spec fn relay_missing_owner_rule(
    method: &str, operation: Option<(&str, Option<&str>)>, result: UnavailableOwnerRoute,
) -> bool {
    let read = method@ == "GET"@ || method@ == "HEAD"@;
    let skills = operation matches Some((op, None)) && op@ == "skills"@;
    let models = operation matches Some((op, None)) && op@ == "models"@;
    let local_files = operation matches Some((op, _)) && op@ == "files"@;
    match result {
        UnavailableOwnerRoute::RetainedSkill => read && skills,
        UnavailableOwnerRoute::Local => (read && models) || local_files,
        UnavailableOwnerRoute::Refuse => !(read && (skills || models)) && !local_files,
    }
}

pub open spec fn relay_settings_hop_rule(settings: bool, routing: bool, proof: bool, result: SettingsHop) -> bool {
    match result {
        SettingsHop::Usual => !settings || routing,
        SettingsHop::Local => settings && !routing && !proof,
        SettingsHop::RefusePeer => settings && !routing && proof,
    }
}

pub open spec fn relay_recovery_rule<T>(
    forwarded: &Result<T, Failure>, write_target: bool, file_read: bool, result: RelayRecovery,
) -> bool {
    let write = relay_write_not_entered_rule(forwarded, true) && write_target;
    match result {
        RelayRecovery::RetainedWrite => write,
        RelayRecovery::TryRead => !write && file_read,
        RelayRecovery::Finish => !write && !file_read,
    }
}

pub open spec fn relay_local_read_rule(file_read: bool, body: usize, owner_changed: bool, result: bool) -> bool {
    result <==> file_read && owner_changed && body == 0
}

}
