use cma_gateway::binding_fence_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_binding_page_limit(limit: u16) {
    let actual = binding_page_limit(limit);
    let first = binding_page_limit(1);
    let last = binding_page_limit(200);
    let refused = binding_page_limit(201);
    let ghost exact = match refused {
        Err(reason) => reason@ == "binding page limit must be between 1 and 200"@,
        _ => false,
    };
    assert((actual is Ok) == (0 < limit <= 200) && first == Ok(1i64) && last == Ok(200i64) && exact); // checks binding_page_limit_rule with binding_fence_cases::check_binding_page_limit in binding_documents::binding_conversation_reads_refuse_invalid_limits_before_generation
}

pub fn check_binding_fence_match(matched: u64) {
    let actual = binding_fence_matched(matched);
    let none = binding_fence_matched(0);
    let one = binding_fence_matched(1);
    let two = binding_fence_matched(2);
    assert((actual == (matched == 1)) && !none && one && !two); // checks binding_fence_match_rule with binding_fence_cases::check_binding_fence_match in binding_documents::binding_fence_requires_one_matched_parent
}

pub fn check_preparation_authority(
    observed: PreparationAuthority<'_>,
    intent: PreparationAuthority<'_>,
) {
    let actual = preparation_authority_matches(observed, intent);
    let original = PreparationAuthority { owner: "owner", manager: "manager", generation: 3, revision: 14 };
    let exact = preparation_authority_matches(original, original);
    let foreign = preparation_authority_matches(
        original, PreparationAuthority { owner: "manager", manager: "owner", ..original },
    );
    let advanced = preparation_authority_matches(
        original, PreparationAuthority { revision: 15, ..original },
    );
    proof {
        reveal_strlit("owner");
        reveal_strlit("manager");
    }
    let ghost meaning = (actual ==> observed.owner@ == intent.owner@ && observed.manager@ == intent.manager@
        && observed.generation == intent.generation && observed.revision == intent.revision)
        && (!actual ==> observed.owner@ != intent.owner@ || observed.manager@ != intent.manager@
            || observed.generation != intent.generation || observed.revision != intent.revision);
    assert(meaning && exact && !foreign && !advanced); // checks preparation_authority_rule with binding_fence_cases::check_preparation_authority in binding_documents::binding_preparation_pins_authority_and_parent_fences
}

pub fn check_preparation_parent_fence(id: &str, revision: u64) {
    let plan = preparation_parent_fence(id, revision);
    let sandbox = preparation_parent_fence("sandbox", 7);
    let workspace = preparation_parent_fence("workspace", 9);
    let ghost exact = plan.id@ == id@ && plan.revision == revision && plan.increment == 1
        && !plan.channel_reuse_cleanup_exists && !plan.workspace_cleanup_admission_exists;
    let ghost concrete = sandbox.id@ == "sandbox"@ && sandbox.revision == 7
        && !sandbox.channel_reuse_cleanup_exists && !sandbox.workspace_cleanup_admission_exists
        && workspace.id@ == "workspace"@ && workspace.revision == 9 && workspace.increment == 1;
    assert(exact && concrete); // checks preparation_parent_fence_rule with binding_fence_cases::check_preparation_parent_fence in binding_documents::binding_preparation_pins_authority_and_parent_fences
}

pub fn check_conversation_fresh_admission(expected: Option<u64>, found: bool, state: ConversationAdmissionState) {
    let actual = conversation_fresh_admission(expected, found, state);
    let provisioning = conversation_fresh_admission(None, false, ConversationAdmissionState::Provisioning);
    let ready = conversation_fresh_admission(None, false, ConversationAdmissionState::Ready);
    let occupied = conversation_fresh_admission(None, true, ConversationAdmissionState::Provisioning);
    let replacement = conversation_fresh_admission(Some(7), false, ConversationAdmissionState::Ready);
    let retiring = conversation_fresh_admission(None, false, ConversationAdmissionState::Retiring);
    let ghost eligible = expected is None && !found && (state is Provisioning || state is Ready);
    assert((actual == eligible) && provisioning && ready && !occupied && !replacement && !retiring); // checks conversation_fresh_admission_rule with binding_fence_cases::check_conversation_fresh_admission in binding_documents::binding_conversation_write_pins_admission_and_revision_fence
}

pub fn check_conversation_write_revision(expected: Option<u64>) {
    let actual = conversation_write_revision(expected);
    let inserted = conversation_write_revision(None);
    let replaced = conversation_write_revision(Some(7));
    let top = conversation_write_revision(Some(u64::MAX));
    let ghost exact = match (expected, actual) {
        (None, ConversationWrite::Insert) => true,
        (Some(expected), ConversationWrite::Replace(revision)) => expected == revision,
        _ => false,
    };
    let ghost retains_limits = match (replaced, top) {
        (ConversationWrite::Replace(7), ConversationWrite::Replace(revision)) => revision == u64::MAX,
        _ => false,
    };
    assert(exact && inserted is Insert && retains_limits); // checks conversation_write_revision_rule with binding_fence_cases::check_conversation_write_revision in binding_documents::binding_conversation_write_pins_admission_and_revision_fence
}

pub fn check_binding_save_plan(expected: Option<i64>, previous: Option<&str>, next: &str) {
    let plan = binding_save_plan(expected, previous, next);
    let insert = binding_save_plan(None, Some("previous"), "next");
    let update = binding_save_plan(Some(i64::MAX), Some("previous"), "next");
    let refused = binding_save_plan(Some(0), None, "next");
    let ghost exact = match (expected, previous, plan) {
        (None, _, BindingSavePlan::Insert(key)) => key@ == next@,
        (Some(expected), Some(prior), BindingSavePlan::Update { revision, previous_key, next_key }) =>
            revision == expected && previous_key@ == prior@ && next_key@ == next@,
        (Some(_), None, BindingSavePlan::Conflict) => true,
        _ => false,
    };
    let ghost concrete = match (insert, update) {
        (BindingSavePlan::Insert(key), BindingSavePlan::Update { revision, previous_key, next_key }) =>
            key@ == "next"@ && revision == i64::MAX && previous_key@ == "previous"@ && next_key@ == "next"@,
        _ => false,
    };
    assert(exact && concrete && refused is Conflict); // checks binding_save_plan_rule with binding_fence_cases::check_binding_save_plan in binding_documents::binding_save_documents_pin_schema_fence_and_retained_key_order
}

pub fn check_pending_binding_page(records: PendingBindingRecords, cursor: Option<&str>, limit: u16) {
    let actual = pending_binding_page_inputs(records, cursor, limit);
    let first = pending_binding_page_inputs(PendingBindingRecords::Bindings, None, 1);
    let last = pending_binding_page_inputs(PendingBindingRecords::Conversations, Some("last-id"), 200);
    let refused = pending_binding_page_inputs(PendingBindingRecords::Bindings, Some("last-id"), 201);
    let ghost meaning = match actual {
        Ok((filter, after, count)) => 0 < count <= 200 && count as int == limit as int
            && (records is Conversations ==> filter is PendingOnly)
            && (records is Bindings ==> filter is PendingOrRecoverable)
            && after == cursor,
        Err(reason) => (limit == 0 || limit > 200)
            && reason@ == "binding page limit must be between 1 and 200"@,
    };
    let ghost ends = match (first, last, refused) {
        (Ok((PendingBindingFilter::PendingOrRecoverable, None, 1)),
         Ok((PendingBindingFilter::PendingOnly, Some(id), 200)),
         Err(reason)) => id@ == "last-id"@
            && reason@ == "binding page limit must be between 1 and 200"@,
        _ => false,
    };
    assert(meaning && ends); // checks pending_binding_page_rule with binding_fence_cases::check_pending_binding_page in binding_documents::pending_binding_pages_preserve_probe_and_find_predicates
}

pub fn check_retain_recovery_authority(mut retained: Option<u32>, observed: u32, agrees: bool) {
    let ghost prior = retained;
    let ghost candidate = observed;
    let actual = retain_recovery_authority(&mut retained, observed, agrees);
    let mut first = None;
    let mut same = Some(7u32);
    let mut changed = Some(7u32);
    let captured = retain_recovery_authority(&mut first, 4u32, false);
    let kept = retain_recovery_authority(&mut same, 7u32, true);
    let refused = retain_recovery_authority(&mut changed, 9u32, false);
    proof {
        reveal_strlit("binding recovery authority changed or is busy");
    }
    let ghost exact = match refused {
        Err(reason) => reason@ == "binding recovery authority changed or is busy"@,
        _ => false,
    };
    assert((prior is None ==> retained == Some(candidate)) && (prior is Some ==> retained == prior) && ((actual is Ok) == (prior is None || agrees)) && captured is Ok && first == Some(4u32) && kept is Ok && same == Some(7u32) && exact && changed == Some(7u32)); // checks retain_recovery_authority_rule with binding_fence_cases::check_retain_recovery_authority in legacy_finalization::binding_recovery_keeps_the_first_sandbox_authority
}

pub fn check_binding_index_observation(mut previous: BindingSafety, name: Option<&str>) {
    let ghost before = binding_safety_flags(previous);
    let mut none = previous;
    none.observe(None);
    let mut keys = previous;
    keys.observe(Some("record.key_sha256_1"));
    let mut associations = previous;
    associations.observe(Some("binding_generation_agent"));
    let mut preparations = previous;
    preparations.observe(Some("binding_id_1_generation_1"));
    let mut unrelated = previous;
    unrelated.observe(Some("binding_id_1_generation_10"));
    previous.observe(name);
    proof {
        reveal_strlit("record.key_sha256_1");
        reveal_strlit("binding_generation_agent");
        reveal_strlit("binding_id_1_generation_1");
        reveal_strlit("binding_id_1_generation_10");
    }
    let ghost (keys_now, associations_now, preparations_now) = binding_safety_flags(previous);
    assert((keys_now || !before.0) && (associations_now || !before.1) && (preparations_now || !before.2) && binding_safety_flags(none) == before && binding_safety_flags(unrelated) == before && binding_safety_flags(keys) == (true, before.1, before.2) && binding_safety_flags(associations) == (before.0, true, before.2) && binding_safety_flags(preparations) == (before.0, before.1, true)); // checks binding_index_observation_rule with binding_fence_cases::check_binding_index_observation in binding_documents::binding_safety_observes_only_exact_index_names
}

pub fn check_binding_key_index(state: BindingSafety, mut observed: BindingSafety, mut unrelated: BindingSafety)
    requires
        binding_safety_flags(observed) == (false, false, false),
        binding_safety_flags(unrelated) == (false, false, false),
{
    let actual = check_key_index(state);
    observed.observe(Some("record.key_sha256_1"));
    unrelated.observe(Some("binding_generation_agent"));
    let accepted = check_key_index(observed);
    let refused = check_key_index(unrelated);
    proof {
        reveal_strlit("record.key_sha256_1");
        reveal_strlit("binding_generation_agent");
        reveal_strlit("binding_id_1_generation_1");
        reveal_strlit("binding uniqueness is unverified; prepare schema and restart");
        assert(binding_safety_flags(observed).0);
        assert(!binding_safety_flags(unrelated).0);
    }
    let ghost exact = match refused {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    let ghost actual_refusal = match actual {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    assert(((actual is Ok) == binding_safety_flags(state).0) && ((actual is Err) ==> actual_refusal) && accepted is Ok && exact); // checks binding_key_index_rule with binding_fence_cases::check_binding_key_index in binding_documents::binding_safety_observes_only_exact_index_names
}

pub fn check_binding_association_index(state: BindingSafety, mut observed: BindingSafety, mut unrelated: BindingSafety)
    requires
        binding_safety_flags(observed) == (false, false, false),
        binding_safety_flags(unrelated) == (false, false, false),
{
    let actual = check_association_index(state);
    observed.observe(Some("binding_generation_agent"));
    unrelated.observe(Some("binding_id_1_generation_1"));
    let accepted = check_association_index(observed);
    let refused = check_association_index(unrelated);
    proof {
        reveal_strlit("binding_generation_agent");
        reveal_strlit("binding_id_1_generation_1");
        reveal_strlit("record.key_sha256_1");
        reveal_strlit("binding uniqueness is unverified; prepare schema and restart");
        assert(binding_safety_flags(observed).1);
        assert(!binding_safety_flags(unrelated).1);
    }
    let ghost exact = match refused {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    let ghost actual_refusal = match actual {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    assert(((actual is Ok) == binding_safety_flags(state).1) && ((actual is Err) ==> actual_refusal) && accepted is Ok && exact); // checks binding_association_index_rule with binding_fence_cases::check_binding_association_index in binding_documents::binding_safety_observes_only_exact_index_names
}

pub fn check_binding_preparation_index(state: BindingSafety, mut observed: BindingSafety, mut unrelated: BindingSafety)
    requires
        binding_safety_flags(observed) == (false, false, false),
        binding_safety_flags(unrelated) == (false, false, false),
{
    let actual = check_preparation_index(state);
    observed.observe(Some("binding_id_1_generation_1"));
    unrelated.observe(Some("record.key_sha256_1"));
    let accepted = check_preparation_index(observed);
    let refused = check_preparation_index(unrelated);
    proof {
        reveal_strlit("binding_id_1_generation_1");
        reveal_strlit("record.key_sha256_1");
        reveal_strlit("binding_generation_agent");
        reveal_strlit("binding uniqueness is unverified; prepare schema and restart");
        assert(binding_safety_flags(observed).2);
        assert(!binding_safety_flags(unrelated).2);
    }
    let ghost exact = match refused {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    let ghost actual_refusal = match actual {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    assert(((actual is Ok) == binding_safety_flags(state).2) && ((actual is Err) ==> actual_refusal) && accepted is Ok && exact); // checks binding_preparation_index_rule with binding_fence_cases::check_binding_preparation_index in binding_documents::binding_safety_observes_only_exact_index_names
}

}
