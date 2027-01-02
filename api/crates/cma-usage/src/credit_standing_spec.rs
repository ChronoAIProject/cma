verus! {

pub open spec fn standing_hint_rule(before: CreditStanding, revision: u64, after: CreditStanding) -> bool {
    after.last == before.last && after.highest_revision >= revision && after.highest_revision >= before.highest_revision
        && (after.highest_revision == revision || after.highest_revision == before.highest_revision)
}

pub open spec fn refresh_pending_rule(standing: CreditStanding, result: bool) -> bool {
    result <==> (standing.highest_revision > 0
        && (standing.last is None || standing.last.unwrap().revision < standing.highest_revision))
}

pub open spec fn standing_response_rule(
    expected: StandingResponseIdentity<'_>, actual: StandingResponseIdentity<'_>, schema: u32,
    kind: &str, funding: &str, reason: &str, low: bool, result: Option<CreditState>,
) -> bool {
    let own = schema == 1 && kind@ == "user"@ && actual.payer@ == expected.payer@
        && actual.issuer@ == expected.issuer@ && actual.service@ == expected.service@;
    let not_billed = reason@ == "not_billed"@;
    let normal = funding@ == "normal"@;
    let restricted = funding@ == "restricted"@;
    match result {
        Some(CreditState::NotBilled) => own && not_billed && normal && !low,
        Some(CreditState::Normal) => own && !not_billed && normal,
        Some(CreditState::Restricted) => own && !not_billed && restricted,
        None => !own || (not_billed && (!normal || low)) || (!not_billed && !normal && !restricted),
    }
}

pub open spec fn valid_answer(before: CreditStanding, incoming: StandingEvidence, now: u64) -> bool {
    episode::standing_revision_admitted_rule(before, incoming, true)
        && incoming.observed_at_ms <= now < incoming.valid_until_ms
        && incoming.valid_until_ms as int - incoming.observed_at_ms as int <= 300_000
        && (incoming.state is NotBilled ==> !incoming.low)
        && (incoming.exhausted_credit ==> incoming.state is Restricted)
        && episode::valid_restricted_episode_rule(incoming, true)
}

pub open spec fn answer_decision_conflict(previous: StandingEvidence, incoming: StandingEvidence) -> bool {
    !episode::episode_follows_rule(previous, incoming, true)
        || (previous.revision == incoming.revision
            && (previous.state as u8 != incoming.state as u8 || previous.low != incoming.low
                || (previous.restricted_since_revision.is_some()
                    && previous.exhausted_credit != incoming.exhausted_credit)))
}

pub open spec fn standing_update_rule(before: CreditStanding, incoming: StandingEvidence, now: u64, result: StandingUpdate) -> bool {
    let valid = valid_answer(before, incoming, now);
    let below = incoming.revision < before.highest_revision || (before.last is Some && incoming.revision < before.last.unwrap().revision);
    let conflict = before.last is Some && answer_decision_conflict(before.last.unwrap(), incoming);
    let old_observation = before.last is Some && incoming.revision == before.last.unwrap().revision
        && incoming.observed_at_ms < before.last.unwrap().observed_at_ms;
    match result {
        StandingUpdate::Invalid => !valid,
        StandingUpdate::Stale => valid && (below || (!conflict && old_observation)),
        StandingUpdate::Conflicting => valid && !below && conflict,
        StandingUpdate::Stored(after) => valid && !below && !conflict && !old_observation
            && after.highest_revision == incoming.revision && after.last == Some(incoming),
    }
}

pub open spec fn effective_answer(standing: CreditStanding, now: u64) -> bool {
    standing.last is Some && standing.last.unwrap().revision >= standing.highest_revision
        && standing.last.unwrap().observed_at_ms <= now < standing.last.unwrap().valid_until_ms
}

pub open spec fn read_standing(read: StandingRead) -> CreditStanding {
    match read {
        StandingRead::Cached(s) | StandingRead::Refreshed(s) | StandingRead::Unknown(s) => s,
    }
}

pub open spec fn may_start_rule(enabled: bool, read: StandingRead, now: u64, resume: bool, result: StartDecision) -> bool {
    let s = read_standing(read);
    let current = s.last is Some && s.last.unwrap().revision == s.highest_revision;
    let effective = current && effective_answer(s, now);
    let restricted = current && s.last.unwrap().state is Restricted;
    let retained_restriction = s.last.is_some() && s.last.unwrap().state is Restricted;
    let initial = s.last is None && s.highest_revision == 0;
    let allows = !enabled
        || (read is Refreshed && initial && !resume)
        || (read is Refreshed && effective && !restricted)
        || (read is Cached && effective && !restricted && !resume)
        || (read is Unknown && !retained_restriction);
    let refuses = enabled && restricted && ((read is Unknown && !resume) || (read is Refreshed && effective));
    match result {
        StartDecision::Allow => allows,
        StartDecision::Refuse => refuses,
        StartDecision::Refresh => enabled && read is Cached && !allows,
        StartDecision::Unavailable => enabled && !(read is Cached) && !allows && !refuses,
    }
}

pub open spec fn must_pause_rule(enabled: bool, read: StandingRead, now: u64, result: bool) -> bool {
    let standing = read_standing(read);
    result <==> (enabled && read is Refreshed && effective_answer(standing, now)
        && standing.last.unwrap().revision == standing.highest_revision
        && standing.last.unwrap().state is Restricted
        && episode::valid_restricted_episode_rule(standing.last.unwrap(), true)
        && now as int - standing.last.unwrap().observed_at_ms as int <= 10_000)
}

pub open spec fn low_checkpoint_rule(standing: CreditStanding, now: u64, result: bool) -> bool {
    result <==> (effective_answer(standing, now)
        && standing.last.unwrap().revision == standing.highest_revision
        && !(standing.last.unwrap().state is NotBilled)
        && standing.last.unwrap().low)
}

}
