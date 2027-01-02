use vstd::string::StringSliceAdditionalSpecFns;

verus! {

#[verifier::prophetic]
pub open spec fn append_carry_source_answers_once<P, E, F: FnOnce() -> Result<Option<P>, E>>(
    head: u64, next_head: u64, parse: F,
) -> bool {
    head == next_head ==> crate::rules::answers_one_result(parse)
}

#[verifier::prophetic]
pub open spec fn append_carry_source_rule<P, E, F: FnOnce() -> Result<Option<P>, E>>(
    head: u64, next_head: u64, parse: F, candidate: Result<Option<P>, E>,
) -> bool {
    if head == next_head { parse.ensures((), candidate) } else { candidate == Ok::<Option<P>, E>(None) }
}

#[verifier::prophetic]
pub open spec fn append_carry_proof_answers_once<'a, H, C, G: Fn(&'a H, &'a H) -> bool, D: Fn(&'a C, &'a C) -> bool>(
    proof: &CarriedProof<'a, H>, current: &CarriedAgent<'a, H, C>, next: &CarriedAgent<'a, H, C>, same_history: G, same_conversation: D,
) -> bool {
    let same_position = proof.revision == current.revision && proof.head == current.head
        && proof.through == current.head && next.head == current.head;
    let current_matches = same_history.ensures((proof.history, current.history), true);
    same_position ==> {
        &&& crate::rules::answers_one_result_for(same_history, proof.history, current.history)
        &&& (current_matches ==> crate::rules::answers_one_result_for(same_history, current.history, next.history))
        &&& (current_matches && same_history.ensures((current.history, next.history), true)
            ==> crate::rules::answers_one_result_for(same_conversation, current.conversation, next.conversation))
    }
}

#[verifier::prophetic]
pub open spec fn append_carry_proof_rule<'a, H, C, G: Fn(&'a H, &'a H) -> bool, D: Fn(&'a C, &'a C) -> bool>(
    proof: &CarriedProof<'a, H>, current: &CarriedAgent<'a, H, C>, next: &CarriedAgent<'a, H, C>,
    same_history: G, same_conversation: D, carried: bool,
) -> bool {
    let position = proof.revision == current.revision && proof.head == current.head
        && proof.through == current.head && next.head == current.head;
    if carried {
        position && same_history.ensures((proof.history, current.history), true)
            && same_history.ensures((current.history, next.history), true)
            && same_conversation.ensures((current.conversation, next.conversation), true)
    } else {
        !position || same_history.ensures((proof.history, current.history), false)
            || same_history.ensures((current.history, next.history), false)
            || same_conversation.ensures((current.conversation, next.conversation), false)
    }
}

pub open spec fn append_row_rule(owner: &str, agent: &str, sequence: u64, head: u64, offset: u64, follows: bool) -> bool {
    follows == (owner@ == agent@ && sequence == head + offset + 1)
}

pub open spec fn append_row_charge_rule(pending: usize, size: usize, maximum: usize, charge: RowCharge) -> bool {
    match charge {
        RowCharge::Oversized => size > maximum,
        RowCharge::Overflow => size <= maximum && pending + size > usize::MAX,
        RowCharge::Charged(total) => size <= maximum && total == pending + size,
    }
}

pub open spec fn append_admission_rule(
    retained: (u64, usize), pending: (u64, usize), limits: (u64, usize), admitted: bool,
) -> bool {
    admitted == (pending.0 == 0
        || retained.0 + pending.0 <= limits.0 && retained.1 + pending.1 <= limits.1)
}

pub open spec fn append_tip_rule(head: u64, rows: u64, through: u64, tip: AppendTip) -> bool {
    match tip {
        AppendTip::Overflow => head + rows > u64::MAX,
        AppendTip::Uncovered => head + rows <= u64::MAX && through != head + rows,
        AppendTip::Head(next) => next == head + rows && through == next,
    }
}

#[verifier::prophetic]
pub open spec fn append_digest_answers_once<'a, R, D, F: Fn(&'a R) -> D>(
    last: Option<&'a R>, hash: F,
) -> bool {
    match last {
        Some(row) => crate::rules::answers_one_result_to(hash, row),
        None => true,
    }
}

#[verifier::prophetic]
pub open spec fn append_digest_rule<'a, R, D, F: Fn(&'a R) -> D>(
    last: Option<&'a R>, retained: D, hash: F, digest: D,
) -> bool {
    match last {
        Some(row) => hash.ensures((row,), digest),
        None => digest == retained,
    }
}

pub open spec fn append_reopen_rule(retained: (u64, usize), limits: (u64, usize), room: bool) -> bool {
    room == (retained.0 + 64 <= limits.0 && retained.1 + 524_288 <= limits.1)
}

pub open spec fn append_integrity_rule<H>(
    measured: MeasuredLog<H>, revision: u64, history: H, record: IntegrityRecord<H>,
) -> bool {
    &&& record.head_seq == measured.entries && record.entry_count == measured.entries
    &&& record.encoded_bytes == measured.bytes && record.head_hash == measured.hash
    &&& record.revision == revision && record.history == history
}

}
