verus! {

pub open spec fn restart_pin_clock_rule(deadline: i64, plan: Option<PinClock>) -> bool {
    &&& (plan is None <==> deadline as int - 4_000 < i64::MIN as int)
    &&& (plan matches Some(clock) ==> {
        &&& clock.cutoff as int + 4_000 == deadline as int
        &&& clock.lease_clock@ == "$$NOW"@
        &&& clock.lease_comparison@ == "$gt"@
        &&& clock.cutoff_comparison@ == "$gt"@
        &&& clock.clock_conversion@ == "$toLong"@
    })
}

pub open spec fn restart_pin_effect_rule<P>(
    runtime: bool, stored: Option<&P>, qualified: Option<bool>, writer: u64, plan: PinEffect<'_, P>,
) -> bool {
    &&& (plan is Conflict <==> !runtime || (qualified matches Some(answer) && !answer))
    &&& (plan is Create <==> runtime && qualified is None && stored is None)
    &&& (plan is Decode <==> runtime && qualified is None && stored is Some)
    &&& (plan matches PinEffect::Decode(row) ==> stored == Some(row))
    &&& (plan is Confirm <==> runtime && (qualified matches Some(answer) && answer))
    &&& (plan matches PinEffect::Confirm { fence, stream } ==> fence == writer && stream is None)
}

pub open spec fn restart_record_step_rule(
    running: bool, acceptance: Option<bool>, lease: Option<bool>, source: Option<bool>,
    open: bool, ledger: Option<bool>, step: RestartRecordStep,
) -> bool {
    let admitted = running && (acceptance matches Some(answer) && answer);
    let held = admitted && (lease matches Some(answer) && answer);
    let qualified = held && (source matches Some(answer) && answer);
    &&& (step is Conflict <==> !running)
    &&& (step is ReadAcceptance <==> running && acceptance is None)
    &&& (step is ReadLease <==> admitted && lease is None)
    &&& (step is CheckSource <==> held && source is None)
    &&& (step is DecodeOpen <==> qualified && !open)
    &&& (step is CheckLedger <==> qualified && open && ledger is None)
    &&& (step is Stored <==> qualified && open && (ledger matches Some(answer) && answer))
    &&& (step is Corrupt <==> running && (acceptance matches Some(answer) && !answer)
        || admitted && (lease matches Some(answer) && !answer) || held && (source matches Some(answer) && !answer)
        || qualified && open && (ledger matches Some(answer) && !answer))
}

pub open spec fn restart_predecessor_step_rule(
    revision: Option<bool>, stop: Option<bool>, consumed: Option<bool>,
    standing: Option<PredecessorStanding>, active: Option<bool>, step: PredecessorStep,
) -> bool {
    let record = (revision matches Some(answer) && answer);
    let valid_stop = record && (stop matches Some(answer) && answer);
    let qualified = valid_stop && (consumed matches Some(answer) && answer);
    let current = qualified && standing == Some(PredecessorStanding::Present);
    &&& (step is ReadStop <==> record && stop is None)
    &&& (step is ReadConsumedOperation <==> valid_stop && consumed is None)
    &&& (step is CheckStanding <==> qualified && standing is None)
    &&& (step is ReadActive <==> current && active is None)
    &&& (step is Consistent <==> revision is None
        || qualified && standing == Some(PredecessorStanding::Consistent)
        || current && (active matches Some(answer) && answer))
    &&& (step is Refused <==> (revision matches Some(answer) && !answer)
        || record && (stop matches Some(answer) && !answer) || valid_stop && (consumed matches Some(answer) && !answer)
        || qualified && standing == Some(PredecessorStanding::Refused)
        || current && (active matches Some(answer) && !answer))
}


pub open spec fn restart_pin_identity_rule(
    expected: PinIdentity<'_>, stored: StoredPin<'_>, valid: bool,
) -> bool {
    let coordinates = (expected.operation@, expected.sandbox@, expected.agent@, expected.effect@)
        == (stored.operation@, stored.sandbox@, stored.slot@, stored.effect@);
    let authority = stored.provenance_fence == expected.origin
        && expected.origin <= stored.write_fence <= expected.writer;
    let target = (stored.workspace matches Some(id) && id@ == expected.workspace@)
        && (expected.conversation matches Some(id) && id@ == stored.conversation@);
    let attachment = stored.attachment_sealed && stored.attachment_key@ == stored.effect@
        && stored.attachment_slot@ == stored.slot@
        && (stored.resume matches Some(id) && id@ == stored.conversation@);
    let payload = (stored.computed_sha256 matches Some(digest) && digest@ == stored.payload_sha256@)
        && stored.stream != Some(0);
    valid <==> coordinates && authority && target && attachment && payload
}

#[verifier::prophetic]
pub open spec fn restart_pin_comparison<'row, P, T, F: FnOnce(&'row T, &'row T) -> bool>(
    commit: PinCommit<'_, P>, expected: &'row T, observed: Option<Option<&'row T>>, same: F,
) -> bool {
    match (commit, observed) {
        (PinCommit::Unknown(_), Some(Some(stored))) => {
            &&& same.requires((stored, expected))
            &&& forall |left: bool, right: bool| #[trigger] same.ensures((stored, expected), left)
                && #[trigger] same.ensures((stored, expected), right) ==> left == right
        },
        _ => !(commit is Unknown) || observed is None || observed == Some(None),
    }
}

#[verifier::prophetic]
pub open spec fn restart_pin_confirmation_rule<'row, P, T, F: FnOnce(&'row T, &'row T) -> bool>(
    commit: PinCommit<'_, P>, expected: &'row T, observed: Option<Option<&'row T>>, same: F,
    step: PinConfirmation<'_, P>,
) -> bool {
    match (commit, observed) {
        (PinCommit::Unchanged, _) => step is Unchanged,
        (PinCommit::Committed(pin), _) => step == PinConfirmation::Dispatch(pin),
        (PinCommit::Unknown(pin), None) => step == PinConfirmation::ReadMajority(pin),
        (PinCommit::Unknown(_), Some(None)) => step is Unconfirmed,
        (PinCommit::Unknown(pin), Some(Some(stored))) => (
            exists |matched: bool| #[trigger] same.ensures((stored, expected), matched)
                && step == if matched { PinConfirmation::Dispatch(pin) } else { PinConfirmation::Unconfirmed }
        ),
    }
}

pub open spec fn restart_open_identity(
    agent: &str, incarnation: u64, conversation: Option<&str>, open: RestartOpen<'_>,
) -> bool {
    let conversation_matches = (open.resume, conversation) matches (Some(reopened), Some(expected))
        && reopened@ == expected@;
    incarnation > 1 && open.incarnation == Some(incarnation) && open.slot@ == agent@
        && open.sealed && conversation_matches
}

pub open spec fn restart_open_matches_rule(
    agent: &str, incarnation: u64, conversation: Option<&str>, open: RestartOpen<'_>, valid: bool,
) -> bool {
    valid <==> restart_open_identity(agent, incarnation, conversation, open)
}

pub open spec fn restart_open_ledger_rule(
    agent: &str, incarnation: u64, conversation: &str, open: Option<RestartOpen<'_>>,
    debt_count: usize, debt: Option<RestartOpenDebt<'_>>, effect_recorded: bool, valid: bool,
) -> bool {
    let dispatched = open matches Some(request)
        && restart_open_identity(agent, incarnation, Some(conversation), request) && debt_count == 1
        && (debt matches Some(item) && item.open && item.operation@ == request.operation@
            && item.digest@ == request.digest@) && !effect_recorded;
    valid <==> open is None && debt_count == 0 || dispatched
}

pub open spec fn restart_work_entry_rule(restarting: bool, requested_stop: bool, allowed: bool) -> bool {
    allowed <==> restarting && !requested_stop
}

}
