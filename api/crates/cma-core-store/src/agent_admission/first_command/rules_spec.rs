verus! {

pub open spec fn same_name(stored: Option<&str>, expected: &str) -> bool {
    stored matches Some(name) && name@ == expected@
}

pub open spec fn first_command_name_rule(stored: Option<&str>, expected: &str, same: bool) -> bool {
    same <==> same_name(stored, expected)
}

pub open spec fn first_command_path_rule(request: FirstRequest<'_>, path: Result<AdmissionPath, Unattributed>) -> bool {
    match path {
        Ok(AdmissionPath::NoFirstMessage) => !request.has_message,
        Ok(AdmissionPath::Trigger) => request.has_message && request.origin is Trigger,
        Ok(AdmissionPath::NonLifecycle) => request.has_message && request.origin is Other,
        Ok(AdmissionPath::Onboarding) => request.has_message && request.origin is Lifecycle && same_name(request.subject, request.owner),
        Err(_) => request.has_message && request.origin is Lifecycle && !same_name(request.subject, request.owner),
    }
}

pub open spec fn first_command_binding_rule(path: AdmissionPath, attaches: bool) -> bool {
    attaches <==> path is Trigger || path is Onboarding
}

pub open spec fn first_command_starting_rule(status: AgentStatus, starting: bool) -> bool {
    starting <==> status is Starting
}

pub open spec fn first_command_operation_rule(kind: MajorOpKind, starts: bool) -> bool {
    starts <==> kind is StartAgent
}

pub open spec fn first_command_fence_rule(stored: u64, admitted: u64, held: bool) -> bool {
    held <==> stored == admitted
}

pub open spec fn first_command_reservation_rule(startup: Option<u64>, policy: Option<u64>, reservation: Reservation) -> bool {
    &&& reservation.waits <==> startup is Some
    &&& reservation.fence == (match startup { Some(fence) => fence, None => 1 })
    &&& reservation.policy == (match policy { Some(revision) => revision, None => 0 })
    &&& reservation.authorized >= 1
    &&& reservation.authorized == reservation.policy || (reservation.policy == 0 && reservation.authorized == 1)
}

pub open spec fn first_command_evidence_rule(stored: StoredEvidence, evidence: FirstEvidence) -> bool {
    let changed = stored.same_input == Some(false);
    let blank = !stored.has_hold && !stored.has_input;
    match evidence {
        FirstEvidence::ChangedInput => changed,
        FirstEvidence::Command => !changed && stored.has_command,
        FirstEvidence::NoCommand => !changed && !stored.has_command && blank,
        FirstEvidence::UnexpectedFunding => !changed && !stored.has_command && !blank,
    }
}

pub open spec fn first_command_message_rule(kept: KeptMessage<'_>, same: bool) -> bool {
    same <==> {
        &&& match kept.admitted_purpose {
            StoredPurpose::Null => kept.purpose is None,
            StoredPurpose::Named(purpose) => kept.purpose == Some(purpose),
            StoredPurpose::Missing | StoredPurpose::Other => false,
        }
        &&& same_name(kept.admitted_payload, kept.payload)
        &&& kept.admitted_desktop == Some(kept.desktop)
    }
}

pub open spec fn source_admitted(source: CommandSource<'_>, operation: &str) -> bool {
    match source {
        CommandSource::Owner { reference, subject, owner, message } => {
            &&& reference@ == operation@
            &&& same_name(subject, owner)
            &&& message matches Some(message) ==> !message.is_bound && message.is_command
        },
        CommandSource::Bound(binding) => binding == Some(BoundMessage { agent: true, command: true, receipt: true }),
        CommandSource::Other => false,
    }
}

pub open spec fn first_command_source_rule(source: CommandSource<'_>, operation: &str, admitted: bool) -> bool {
    admitted <==> source_admitted(source, operation)
}

pub open spec fn first_command_stored_rule(stored: StoredCommand<'_>, admitted: bool) -> bool {
    admitted <==> {
        &&& stored.fence > 0
        &&& stored.operation@.len() > 0
        &&& stored.names_operation
        &&& stored.command.0@ == stored.command.1@
        &&& same_name(stored.response.0, stored.response.1)
        &&& stored.agent.0@ == stored.agent.1@
        &&& stored.same_receipt
        &&& source_admitted(stored.source, stored.operation)
    }
}

pub open spec fn first_command_waiting_rule(status: Option<&str>, waits: bool) -> bool {
    waits <==> same_name(status, "pending_startup")
}

pub open spec fn first_command_hold_rule(stored: StoredHold<'_>, actual: Option<&str>, same: bool) -> bool {
    same <==> match stored {
        StoredHold::Null => actual is None,
        StoredHold::Key(key) => same_name(actual, key),
        StoredHold::Other => false,
    }
}

/// No turn has touched this hold.
pub open spec fn untouched(used: FundUse) -> bool {
    &&& !used.settled && !used.stopped && !used.usage_is_final
    &&& !used.has_model_calls && !used.has_turn && !used.has_runtime
    &&& used.observed == 0
}

pub open spec fn first_command_funding_rule(funded: FundedCommand<'_>, waits: bool, valid: bool) -> bool {
    valid <==> {
        &&& same_name(funded.key.0, funded.key.1)
        &&& same_name(funded.owner.0, funded.owner.1)
        &&& same_name(funded.agent.0, funded.agent.1)
        &&& funded.policy_is_valid
        &&& funded.reserved_units > 0
        &&& waits ==> untouched(funded.used)
    }
}

/// Every status of a command after its startup.
pub open spec fn after_startup(status: Seq<char>) -> bool {
    ||| status == "queued"@ || status == "running"@ || status == "in_progress"@ || status == "waiting_action"@
    ||| status == "completed"@ || status == "failed"@ || status == "cancelled"@ || status == "interrupted"@
}

pub open spec fn first_command_release_rule(release: Release<'_>, fence: i64, released: bool) -> bool {
    released <==> {
        &&& release.names_operation
        &&& release.fence == Some(fence)
        &&& release.status matches Some(status) && after_startup(status@)
        &&& release.same_receipt
    }
}

pub open spec fn first_command_new_rule<C>(reserved: Reserved<C>, taken: Result<C, EarlierCommand>) -> bool {
    match taken {
        Ok(command) => reserved == Reserved::New(command),
        Err(EarlierCommand) => reserved is Earlier,
    }
}

pub open spec fn first_command_absent_rule(reused: bool, stands: bool) -> bool {
    reused <==> !stands
}

pub open spec fn first_command_sender_rule(kind: AgentSourceKind, evidence: SenderEvidence) -> bool {
    &&& evidence is Owner <==> kind is Api
    &&& evidence is Binding <==> kind is Trigger || kind is Onboarding
    &&& evidence is Nothing <==> kind is UserInterface || kind is Channel
}

} // verus!
