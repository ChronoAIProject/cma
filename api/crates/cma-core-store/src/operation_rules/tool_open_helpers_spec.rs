verus! {

#[verifier::prophetic]
pub open spec fn tool_open_subject_answer<'a, A, F: FnOnce(&'a A) -> bool>(record: &'a A, qualify: F) -> bool {
    &&& qualify.requires((record,))
    &&& forall |one: bool, other: bool| #[trigger] qualify.ensures((record,), one)
        && #[trigger] qualify.ensures((record,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn tool_open_subject_rule<'a, A, F: FnOnce(&'a A) -> bool>(
    observed: Option<&'a A>, qualify: F, subject: Option<&'a A>,
) -> bool {
    let accepted = observed matches Some(record) && (exists |answer: bool| #[trigger] qualify.ensures((record,), answer) && answer);
    &&& (subject is None <==> !accepted)
    &&& (subject is Some ==> subject == observed)
}

pub open spec fn tool_open_parent_pair_rule<'a, A, T>(
    agent: Option<&'a A>, tree: Option<&'a T>, pair: Option<(&'a A, &'a T)>,
) -> bool {
    &&& (pair is None <==> agent is None || tree is None)
    &&& (pair matches Some((a, t)) ==> agent == Some(a) && tree == Some(t))
}

pub open spec fn tool_open_lineage_rule<E>(observed: Result<(), E>, valid: bool) -> bool {
    valid <==> (observed is Ok)
}

pub open spec fn tool_open_decoded_rule<T, E>(observed: Result<T, E>, decoded: Option<T>) -> bool {
    &&& (decoded is None <==> observed is Err)
    &&& (decoded matches Some(record) ==> observed == Ok(record))
}

pub open spec fn tool_open_settled_entry_rule(
    tree: WorktreeStatus, expected: Option<&str>, observed: Option<&str>, valid: bool,
) -> bool {
    valid <==> tree is Ready && ((expected, observed) matches (Some(expected), Some(observed))
        && expected@ == observed@)
}

pub open spec fn tool_open_witness_fence_rule(expected: u64, observed: Option<u64>, current: bool) -> bool {
    current <==> observed == Some(expected)
}

pub open spec fn tool_open_settled_route_rule<'a, S>(
    kind: Option<&str>, operation_present: bool, kind_present: bool,
    settlement: Option<&'a S>, route: SettledOpenRoute<'a, S>,
) -> bool {
    let restart = kind matches Some(kind) && kind@ == "restart_agent"@;
    let inactive = !operation_present && !kind_present;
    &&& (route is Restart <==> restart && settlement is Some)
    &&& (route matches SettledOpenRoute::Restart(record) ==> settlement == Some(record))
    &&& (route is Startup <==> !restart && inactive)
    &&& (route is Refuse <==> restart && settlement is None || !restart && !inactive)
}

#[verifier::prophetic]
pub open spec fn tool_open_provenance_answer<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    stored: &'a P, expected: &'a P, same: F,
) -> bool {
    &&& same.requires((stored, expected))
    &&& forall |one: bool, other: bool| #[trigger] same.ensures((stored, expected), one)
        && #[trigger] same.ensures((stored, expected), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn tool_open_provenance_equal<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    stored: &'a P, expected: &'a P, same: F,
) -> bool {
    exists |answer: bool| #[trigger] same.ensures((stored, expected), answer) && answer
}

pub open spec fn tool_open_saved_settlement(
    settled: Option<OpenSettlement<'_>>, operation: &str, fence: u64, revision: u64,
) -> bool {
    settled is None || (settled matches Some(s)
        && (s.operation matches Some(op) && op@ == operation@)
        && s.fence == Some(fence)
        && (s.generation matches Some(generation) && generation <= revision))
}

#[verifier::prophetic]
pub open spec fn tool_open_startup_witness_rule<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    expected: &OpenStartupExpected<'a, P>, witness: &OpenStartupWitness<'a, P>, same: F, valid: bool,
) -> bool {
    valid <==> expected.operation@.len() > 0
        && tool_open_saved_settlement(witness.settlement, expected.operation, expected.write_fence, expected.revision)
        && witness.originating_fence == Some(expected.originating_fence)
        && (witness.request_digest matches Some(digest) && digest@ == expected.request_digest@)
        && (witness.created_at matches Some(created) && created@ == expected.created_at@)
        && (witness.provenance matches Some(provenance) && tool_open_provenance_equal(provenance, expected.provenance, same))
        && (witness.agent@, witness.effect_id@, witness.derived_effect@, witness.proof_digest@, witness.write_fence)
            == (expected.agent@, expected.effect_id@, expected.effect_id@, expected.request_digest@, expected.write_fence)
        && (expected.conversation matches Some(conversation) && conversation@ == witness.conversation@)
        && expected.generation == Some(witness.generation)
        && (witness.path@, witness.branch@, witness.base_commit@) == (expected.path@, expected.branch@, expected.base_commit@)
}


#[verifier::prophetic]
pub open spec fn tool_open_provenance_rule<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observed: Option<&'a P>, expected: &'a P, same: F, valid: bool,
) -> bool {
    valid <==> (observed matches Some(stored) && tool_open_provenance_equal(stored, expected, same))
}

pub open spec fn tool_open_restart_dispatch_rule(
    tree: WorktreeStatus, expected: OpenRestartDispatch<'_>, observed: OpenRestartDispatch<'_>,
    derived: &str, valid: bool,
) -> bool {
    valid <==> (tree is Ready)
        && (observed.fence, observed.effect@, derived@, observed.digest@)
            == (expected.fence, expected.effect@, expected.effect@, expected.digest@)
}

pub open spec fn tool_open_restart_attachment_rule(
    digest: &str, agent: &str, conversation: Option<&str>, effect: &str,
    observed: OpenRestartAttachment<'_>, valid: bool,
) -> bool {
    valid <==> (observed.digest@, observed.agent@, observed.operation@) == (digest@, agent@, effect@)
        && open_optional_text_rule(observed.conversation, conversation)
        && open_optional_text_rule(observed.live_conversation, conversation)
        && open_optional_text_rule(observed.resume, conversation)
}

pub open spec fn open_optional_text_rule(left: Option<&str>, right: Option<&str>) -> bool {
    left is None && right is None
        || (left matches Some(left) && (right matches Some(right) && left@ == right@))
}

pub open spec fn tool_open_optional_text_rule(left: Option<&str>, right: Option<&str>, valid: bool) -> bool {
    valid <==> open_optional_text_rule(left, right)
}

pub open spec fn tool_open_restart_witness_tag_rule(observed: Option<&str>, valid: bool) -> bool {
    valid <==> (observed matches Some(kind) && kind@ == "restart"@)
}

}
