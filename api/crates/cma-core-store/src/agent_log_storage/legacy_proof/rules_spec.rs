// What a stored prefix of a legacy Agent log proves.

verus! {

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

}
