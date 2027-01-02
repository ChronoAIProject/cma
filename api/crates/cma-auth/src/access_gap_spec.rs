verus! {

pub open spec fn key_step_rule(
    enabled: bool, status: Option<u16>, renewed: bool, result: KeyStep,
) -> bool {
    let rejected = enabled && status == Some(401u16);
    &&& result is Renew <==> rejected && !renewed
    &&& result is Wait <==> (enabled && status is None) || (rejected && renewed)
    &&& result is Existing <==> !enabled || (status is Some && !rejected)
}

pub open spec fn press_step_rule(
    person: bool, session: bool, enabled: bool, working: bool, renewable: bool, attempted: bool, result: PressStep,
) -> bool {
    let allowed = person && session && enabled;
    let recheck = renewable && !attempted;
    &&& result is Refuse <==> !person || !session
    &&& result is Unavailable <==> person && session && !enabled
    &&& result is Renew <==> allowed && recheck
    &&& result is Fetch <==> allowed && !recheck && !working
    &&& result is Wake <==> allowed && !recheck && working
}

pub open spec fn access_end_rule(
    waiting: bool, missing: bool, deadline: bool, result: AccessEnd,
) -> bool {
    &&& result is MissingService <==> missing
    &&& result is TimedOut <==> waiting && !missing && deadline
    &&& result is Ordinary <==> !missing && (!waiting || !deadline)
}

pub open spec fn recheck_handle_rule(
    same_owner: bool, same_incarnation: bool, same_handle: bool, before: u64, after: u64, result: bool,
) -> bool {
    let retained = same_owner && same_incarnation && same_handle;
    result <==> retained && after as int == before as int + 1
}

pub open spec fn binding_offer_rule(
    status: Option<u16>, code: Option<&str>, result: BindingOffer,
) -> bool {
    let offered = status == Some(400u16) && code.is_some() && code.unwrap()@ =~= "invalid_request"@;
    let server = status.is_some() && 500 <= status.unwrap() <= 599;
    let fault = status.is_none() || status == Some(429u16) || server;
    &&& result is Offered <==> offered
    &&& result is Fault <==> fault
    &&& result is Off <==> !offered && !fault
}

pub open spec fn key_text(input: Option<&str>, value: &str) -> bool {
    input is Some && input->0@ == value@
}

pub open spec fn key_access_rule(observation: KeyObservation<'_>, result: KeyAction) -> bool {
    match observation {
        KeyObservation::Owner(usage) =>
            result == if usage is Maintenance { KeyAction::MaintenanceOwner } else { KeyAction::PreparationOwner },
        KeyObservation::Token { usage, present } => {
            &&& result is ConfirmOffer <==> !present
            &&& result is Fingerprint <==> present && !(usage is Legacy)
            &&& result is Prepare <==> present && usage is Legacy
        },
        KeyObservation::Review { usage, auth } =>
            result == if usage is Revive && auth { KeyAction::ReviewConsent } else { KeyAction::Prepare },
        KeyObservation::Consent { missing } =>
            result == if missing { KeyAction::KeepFailure } else { KeyAction::Prepare },
        KeyObservation::Offer { usage, auth } => {
            let eligible = (usage is Create || usage is Revive) && auth;
            &&& result is CheckSwitch <==> eligible
            &&& result is Off <==> !eligible
        },
        KeyObservation::Switch { off } =>
            result == if off { KeyAction::Off } else { KeyAction::ReadReceipt },
        KeyObservation::Receipt(answer) => {
            &&& result is Offered <==> answer is Some && answer->0
            &&& result is Probe <==> answer is Some && !answer->0
            &&& result is Unavailable <==> answer is None
        },
        KeyObservation::Probe(answer) => {
            &&& result is Remember <==> answer is Offered
            &&& result is Off <==> answer is Off
            &&& result is Unavailable <==> answer is Fault
        },
        KeyObservation::Remembered(answer) =>
            result == if answer is Some && answer->0 { KeyAction::Offered } else { KeyAction::Unavailable },
        KeyObservation::Failure { usage, problem, offered, renewed, selected } => {
            let lifecycle = usage is Create || usage is Revive;
            let review = lifecycle && offered;
            let consent = review && problem is MissingConsent && !renewed;
            let scope = review && problem is Service && selected;
            let refusal = lifecycle && problem == KeyFailure::Refused(401u16);
            &&& result is Renew <==> consent
            &&& result is CheckScope <==> scope
            &&& result is Unauthorized <==> refusal
            &&& result is KeepFailure <==> !(consent || scope || refusal)
        },
        KeyObservation::Scope(status) =>
            result == if status == Some(401u16) { KeyAction::Unauthorized } else { KeyAction::KeepFailure },
        KeyObservation::Unauthorized { confirmed } =>
            result == if confirmed { KeyAction::Offered } else { KeyAction::ConfirmOffer },
        KeyObservation::Renewed { off, original, live, confirmed } => {
            let restore = off && original;
            &&& result is KeepFailure <==> restore
            &&& result is RetryPreparation <==> live && !restore
            &&& result is MissingAuthority <==> !live && off && !original
            &&& result is Wait <==> !live && !off && confirmed
            &&& result is ConfirmOffer <==> !live && !off && !confirmed
        },
        KeyObservation::Finish { expired } =>
            result == if expired { KeyAction::RequireScope } else { KeyAction::Ready },
        KeyObservation::Selection { effective, initial, github, broker } => {
            let supported = effective is Some && effective->Some_0.0@ == github@;
            let same = initial is Some && effective is Some
                && initial->Some_0.0@ == effective->Some_0.0@
                && initial->Some_0.1@ == effective->Some_0.1@;
            let need = if same { Some(initial->Some_0.2) } else { None };
            &&& result is Prepare <==> effective is None
            &&& result is Unsupported <==> effective is Some && !supported
            &&& result is Unavailable <==> supported && !broker
            &&& result == KeyAction::Verify(need) <==> supported && broker
        },
        KeyObservation::Broker { refused, absent } =>
            result == if refused || absent { KeyAction::ServiceNotGranted } else { KeyAction::Unavailable },
        KeyObservation::Route { valid, attached } => {
            &&& result is Ready <==> valid
            &&& result is InvalidRoute <==> !valid && !attached
            &&& result is InvalidRepository <==> !valid && attached
        },
        KeyObservation::Identity { operation, origin, recorded_operation, recorded_origin } => {
            let exact = key_text(recorded_operation, operation) && key_text(recorded_origin, origin);
            result == if exact { KeyAction::Current } else { KeyAction::Ignore }
        },
        KeyObservation::Confirmation { state } => {
            let saved = key_text(state, "waiting") || key_text(state, "offered");
            result == if saved { KeyAction::Offered } else { KeyAction::Off }
        },
        KeyObservation::Write { operation, offered, missing } => {
            let create = operation is Provision || operation is ClaimPrepared;
            let allowed = (operation is Revive || (create && !missing)) && !(offered && missing);
            if allowed {
                result matches KeyAction::Record { status, state, before, reserved, protected, require_lease } && {
                    &&& require_lease
                    &&& status@ == if create { "provisioning"@ } else { "reviving"@ }
                    &&& state@ == if missing { "missing"@ } else if offered { "offered"@ } else { "waiting"@ }
                    &&& before@ == "$lt"@ && reserved@ == "reserved"@
                    &&& if offered { key_text(protected, "waiting") } else { protected is None }
                }
            } else {
                result is Ignore
            }
        },
        KeyObservation::Matched { count } =>
            result == if count == 1 { KeyAction::Saved } else { KeyAction::Ignore },
        KeyObservation::Revive { failure, write } => {
            let receipt = failure is Missing || failure is Waiting;
            let note = receipt && write is None;
            let answered = write is Some && write->0 is Some;
            let lost = receipt && answered && !write->0->0;
            let fatal = failure is Other || (failure is Missing && answered && write->0->0);
            &&& result is Note <==> note
            &&& result is LostClaim <==> lost
            &&& result is Fatal <==> fatal
            &&& result == KeyAction::RetryAfter(1u64) <==> !(note || lost || fatal)
        },
        KeyObservation::Outcome { state, revive, guidance, deadline } => {
            let check = revive && key_text(state, "missing");
            if check && guidance is None {
                result is ReadGuidance
            } else {
                let missing = check && guidance is Some && guidance->0;
                result matches KeyAction::End(end)
                    && access_end_rule(key_text(state, "waiting"), missing, deadline, end)
            }
        },
        KeyObservation::Parent { class } =>
            result == KeyAction::End(if key_text(class, "sandbox_create_access_timeout") { AccessEnd::TimedOut } else { AccessEnd::Ordinary }),
    }
}
}
