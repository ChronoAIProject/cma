verus! {

use vstd::string::StringSliceAdditionalSpecFns;

#[verifier::prophetic]
pub open spec fn legacy_proof_start_answers_once<P, E, F: FnOnce() -> Result<Option<P>, E>>(
    quarantined: bool, parse: F,
) -> bool {
    !quarantined ==> crate::rules::answers_one_result(parse)
}

#[verifier::prophetic]
pub open spec fn legacy_proof_start_rule<P, E, F: FnOnce() -> Result<Option<P>, E>>(
    quarantined: bool, head: u64, parse: F, start: Result<ProofStart<P>, E>,
) -> bool {
    match start {
        Ok(ProofStart::Quarantined) => quarantined,
        Ok(ProofStart::ProbeEmptyLog) => !quarantined && head == 0 && parse.ensures((), Ok(None)),
        Ok(ProofStart::Unproved) => !quarantined && head > 0 && parse.ensures((), Ok(None)),
        Ok(ProofStart::Stored(proof)) => !quarantined && parse.ensures((), Ok(Some(proof))),
        Err(error) => !quarantined && parse.ensures((), Err(error)),
    }
}

pub open spec fn legacy_zero_digest(digest: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < digest.len() ==> #[trigger] digest[i] == 0
}

pub open spec fn legacy_zero_digest_rule(digest: &[u8], zero: bool) -> bool {
    zero == legacy_zero_digest(digest@)
}

// An Agent has one history.
#[verifier::prophetic]
pub open spec fn one_history<const N: usize, H: FnOnce() -> [u8; N]>(own: H) -> bool {
    forall |a: [u8; N], b: [u8; N]| #[trigger] own.ensures((), a) && #[trigger] own.ensures((), b) ==> a@ == b@
}

// The checkpoint either agrees with the Agent or it does not.
#[verifier::prophetic]
pub open spec fn one_checkpoint_answer<F: FnOnce() -> bool>(agrees: F) -> bool {
    !(agrees.ensures((), true) && agrees.ensures((), false))
}

// The checkpoint gives this answer, and it cannot give the other one.
#[verifier::prophetic]
pub open spec fn checkpoint_answers<F: FnOnce() -> bool>(agrees: F, answer: bool) -> bool {
    agrees.ensures((), answer) && !agrees.ensures((), !answer)
}

pub open spec fn legacy_empty_log_rule<R>(row: Option<&R>, empty: bool) -> bool {
    empty == (row is None)
}

pub open spec fn legacy_prefix_evidence(stored: &StoredPrefix<'_>, history: Seq<u8>) -> LegacyPrefixEvidence {
    LegacyPrefixEvidence {
        head: stored.head,
        entries: stored.entries,
        bytes: stored.bytes,
        through: stored.through,
        history_matches: stored.history@ == history,
        zero_head_hash: legacy_zero_digest(stored.head_hash@),
    }
}

// The stored prefix has this shape for the one history of its Agent.
#[verifier::prophetic]
pub open spec fn legacy_own_shape<const N: usize, H: FnOnce() -> [u8; N]>(
    stored: &StoredPrefix<'_>, own: H, limits: &PrefixLimits, shape: bool,
) -> bool {
    one_history(own) && exists |history: [u8; N]| #[trigger] own.ensures((), history)
        && crate::agent_log_reader_rules::legacy_agent_prefix_shape(
            &legacy_prefix_evidence(stored, history@), limits.entries, limits.bytes, shape)
}

#[verifier::prophetic]
pub open spec fn legacy_prefix_admission_rule<const N: usize, H: FnOnce() -> [u8; N], F: FnOnce() -> bool>(
    stored: &StoredPrefix<'_>, own: H, revision: u64, captured: (u64, u64), limits: &PrefixLimits,
    checkpoint_valid: bool, agrees: F, admission: PrefixAdmission,
) -> bool {
    let state = |state| crate::agent_log_reader_rules::legacy_agent_prefix_state(
        stored.head, revision, captured.0, captured.1, state);
    match admission {
        PrefixAdmission::Ahead => state(LegacyPrefixState::Ahead),
        PrefixAdmission::Stale => state(LegacyPrefixState::Stale) && legacy_own_shape(stored, own, limits, true),
        PrefixAdmission::Current => state(LegacyPrefixState::Current) && legacy_own_shape(stored, own, limits, true)
            && (checkpoint_valid ==> checkpoint_answers(agrees, true)),
        PrefixAdmission::Corrupt => !state(LegacyPrefixState::Ahead) && (legacy_own_shape(stored, own, limits, false)
            || state(LegacyPrefixState::Current) && checkpoint_valid && checkpoint_answers(agrees, false)),
    }
}

pub open spec fn legacy_tail_row_rule(row: &TailRow<'_>, agent: &str, head: u64, digest: Seq<u8>, proved: bool) -> bool {
    proved == (row.agent@ == agent@ && row.sequence == head && row.digest@ == digest)
}

pub open spec fn legacy_prefix_outcome_rule<R>(successor: Option<&R>, checkpoint_valid: bool, outcome: PrefixOutcome) -> bool {
    &&& (outcome is Corrupt) == (successor is Some)
    &&& (outcome is Proved) == (successor is None && checkpoint_valid)
}

pub open spec fn legacy_anchor_current_rule(stored: Option<(u64, u64)>, captured: (u64, u64), current: bool) -> bool {
    current == (stored == Some(captured))
}

pub open spec fn legacy_corruption_audit_rule(quarantined: bool, result: ProofResult, audited: bool) -> bool {
    audited == (!quarantined && result is Corrupt)
}

#[verifier::prophetic]
pub open spec fn legacy_proof_quarantine_answers_once<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    caller: &'a C, exception: &'a C, equal: F, result: ProofResult,
) -> bool {
    result is Corrupt ==> crate::rules::answers_one_result_for(equal, caller, exception)
}

#[verifier::prophetic]
pub open spec fn legacy_proof_quarantine_rule<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    caller: &'a C, exception: &'a C, equal: F, result: ProofResult, quarantine: bool,
) -> bool {
    if quarantine {
        result is Corrupt && equal.ensures((caller, exception), false)
    } else {
        result is Corrupt ==> equal.ensures((caller, exception), true)
    }
}

pub open spec fn legacy_proof_disclosure_rule(bounded: bool, result: ProofResult, disclosure: &Disclosure) -> bool {
    &&& disclosure.summary == (bounded && result is Proved)
    &&& disclosure.scan == if bounded && result is Proved { Some(ScanNote::Avoided) }
        else if bounded && result is Unproved { Some(ScanNote::Fallback) } else { None }
}

pub open spec fn legacy_quarantine_note_rule(bounded: bool, quarantined: bool, noted: bool) -> bool {
    noted == (bounded && quarantined)
}

#[verifier::prophetic]
pub open spec fn legacy_agent_unchanged_answers_once<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A, agent: &'a A, equal: F,
) -> bool {
    crate::rules::answers_one_result_for(equal, stored, agent)
}

#[verifier::prophetic]
pub open spec fn legacy_agent_unchanged_rule<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A, agent: &'a A, equal: F, unchanged: bool,
) -> bool {
    equal.ensures((stored, agent), unchanged)
}

pub open spec fn legacy_reader_format_rule<T>(format: Option<&T>, legacy: bool) -> bool {
    legacy == (format is None)
}

pub open spec fn legacy_row_rule<T>(unchanged: bool, format: Option<&T>, serves: bool) -> bool {
    serves <==> unchanged && format is None
}

pub open spec fn legacy_same_digest_rule(left: &[u8], right: &[u8], same: bool) -> bool {
    same == (left@ == right@)
}

pub open spec fn legacy_prefix_result_rule(checked: Result<bool, Option<crate::store_error_name::StoreErrorName>>, named: ProofResult) -> bool {
    &&& (named is Proved <==> (checked matches Ok(present) && present))
    &&& (named is Unproved <==> (checked matches Ok(present) && !present))
    &&& (named is Corrupt <==> (checked matches Err(Some(error)) && error is Corrupt))
}

}
