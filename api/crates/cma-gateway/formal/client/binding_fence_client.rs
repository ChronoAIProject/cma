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

pub fn check_tool_agent_identity_field(fields: (Option<&str>, Option<&str>)) {
    let actual = tool_agent_identity_field(fields);
    let same = tool_agent_identity_field((Some("owner"), Some("owner")));
    let changed = tool_agent_identity_field((Some("owner"), Some("other")));
    let absent = tool_agent_identity_field((None, Some("owner")));
    let empty = tool_agent_identity_field((Some(""), Some("")));
    proof {
        reveal_strlit("");
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    let ghost matches = match fields {
        (Some(left), Some(right)) => left@ == right@ && left@.len() > 0,
        _ => false,
    };
    let ghost retained = match same {
        Some(value) => value@ == "owner"@,
        None => false,
    };
    assert((actual is Some) == matches && retained && changed is None && absent is None && empty is None); // checks tool_agent_identity_field_rule with binding_fence_cases::check_tool_agent_identity_field in binding_documents::provider_tool_agent_identity_requires_matching_nonempty_fields
}

pub fn check_tool_agent_identity(requested: &str, observed: ToolAgentIdentityFields<'_>) {
    let actual = tool_agent_identity(requested, observed);
    let matching = ToolAgentIdentityFields {
        agent_id: Some("agent"), owner: (Some("owner"), Some("owner")),
        sandbox_id: (Some("sandbox"), Some("sandbox")), creation_key: (Some("create"), Some("create")),
    };
    let accepted = tool_agent_identity("agent", matching);
    let different = tool_agent_identity("other", matching);
    let missing = tool_agent_identity("agent", ToolAgentIdentityFields {
        creation_key: (Some("create"), None), ..matching
    });
    proof {
        reveal_strlit("agent");
        reveal_strlit("other");
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("create");
    }
    let ghost exact = match actual {
        Some(identity) => identity.agent_id@ == requested@ && identity.owner@.len() > 0
            && identity.sandbox_id@.len() > 0 && identity.creation_key@.len() > 0,
        None => true,
    };
    let ghost witness = match accepted {
        Some(identity) => identity.agent_id@ == "agent"@ && identity.owner@ == "owner"@
            && identity.sandbox_id@ == "sandbox"@ && identity.creation_key@ == "create"@,
        None => false,
    };
    assert(exact && witness && different is None && missing is None); // checks tool_agent_identity_rule with binding_fence_cases::check_tool_agent_identity in binding_documents::provider_tool_agent_identity_requires_matching_nonempty_fields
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

pub fn check_binding_keep_alive(
    binding_sandbox: &str, sandbox: &str, binding_owner: &str, owner: &str, setting: Option<bool>,
) {
    let actual = binding_keep_alive(binding_sandbox, sandbox, binding_owner, owner, setting);
    let keep = binding_keep_alive("home", "home", "owner", "owner", Some(true));
    let fence = binding_keep_alive("home", "home", "owner", "owner", None);
    let other = binding_keep_alive("home", "home", "different", "owner", Some(true));
    proof {
        reveal_strlit("home");
        reveal_strlit("different");
        reveal_strlit("owner");
    }
    let ghost exact = if binding_sandbox@ != sandbox@ || binding_owner@ != owner@ {
        actual is Conflict
    } else {
        !(actual is Conflict) && ((actual is Keep) == (setting == Some(true)))
    };
    assert(exact && keep is Keep && fence is Fence && other is Conflict); // checks binding_keep_alive_rule with binding_fence_cases::check_binding_keep_alive in binding_documents::binding_keep_alive_requires_exact_parent_and_setting
}

pub fn check_binding_reset_input(continuation: bool, binding: Option<u32>, event: Option<u64>) {
    let actual = binding_reset_input(continuation, binding, event);
    let fresh = binding_reset_input(false, Some(3u32), Some(7u64));
    let continued = binding_reset_input(true, Some(3u32), Some(7u64));
    let unbound = binding_reset_input(false, None::<u32>, Some(7u64));
    let ghost exact = match (continuation, binding, event) {
        (false, Some(binding), Some(event)) => actual == Some((binding, event)),
        _ => actual is None,
    };
    assert(exact && fresh == Some((3u32, 7u64)) && continued is None && unbound is None); // checks binding_reset_input_rule with binding_fence_cases::check_binding_reset_input in binding_documents::binding_command_fences_use_exact_authority_and_fresh_input
}

pub fn check_binding_authority_start(authority: &[u8]) {
    let actual = binding_authority_start(authority);
    let prefix: &[u8] = &[b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let wrong: &[u8] = &[b'B', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let short: &[u8] = &[b'b', b'i', b'n', b'd', b'i', b'n', b'g'];
    let accepted = binding_authority_start(prefix);
    let uppercase = binding_authority_start(wrong);
    let truncated = binding_authority_start(short);
    proof {
        assert(prefix@ =~= seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':']);
        assert(wrong@[0] != prefix@[0]);
        assert(short.len() == 7);
    }
    assert((actual is Some ==> actual == Some(8) && authority.len() >= 8) && accepted == Some(8) && uppercase is None && truncated is None); // checks binding_authority_start_rule with binding_fence_cases::check_binding_authority_start in binding_documents::binding_command_fences_use_exact_authority_and_fresh_input
}

pub fn check_managed_tool_conversation_required(
    creation_key: &[u8], sandbox_endpoint: bool, binding_endpoint: bool,
) {
    let actual = managed_tool_conversation_required(creation_key, sandbox_endpoint, binding_endpoint);
    let prefix: &[u8] = &[b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let neighbor: &[u8] = &[b'b', b'i', b'n', b'd', b'i', b'n', b'g', b'/'];
    let sandbox_only = managed_tool_conversation_required(prefix, true, false);
    let binding_only = managed_tool_conversation_required(prefix, false, true);
    let no_endpoint = managed_tool_conversation_required(prefix, false, false);
    let wrong_prefix = managed_tool_conversation_required(neighbor, true, true);
    proof {
        assert(prefix@ =~= seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':']);
        assert(neighbor@[7] != prefix@[7]);
    }
    let ghost managed = creation_key.len() >= 8 && (forall |i: int| 0 <= i < 8 ==> creation_key@[i] == prefix@[i]);
    assert(actual == (managed && (sandbox_endpoint || binding_endpoint)) && sandbox_only && binding_only && !no_endpoint && !wrong_prefix); // checks managed_tool_conversation_rule with binding_fence_cases::check_managed_tool_conversation_required in binding_documents::managed_tool_requires_conversation_only_with_a_retained_endpoint
}

pub fn check_binding_save_plan(expected: Option<u64>, previous: Option<&str>, next: &str) {
    let plan = binding_save_plan(expected, previous, next);
    let insert = binding_save_plan(None, Some("previous"), "next");
    let update = binding_save_plan(Some(i64::MAX as u64), Some("previous"), "next");
    let refused = binding_save_plan(Some(0), None, "next");
    let overflow = binding_save_plan(Some(i64::MAX as u64 + 1), None, "next");
    let ghost exact = match (expected, previous, plan) {
        (None, _, BindingSavePlan::Insert(key)) => key@ == next@,
        (Some(expected), Some(prior), BindingSavePlan::Update { revision, previous_key, next_key }) =>
            revision as int == expected as int && previous_key@ == prior@ && next_key@ == next@,
        (Some(expected), None, BindingSavePlan::Conflict) => expected <= i64::MAX as u64,
        (Some(expected), _, BindingSavePlan::RevisionOutOfRange) => expected > i64::MAX as u64,
        _ => false,
    };
    let ghost concrete = match (insert, update) {
        (BindingSavePlan::Insert(key), BindingSavePlan::Update { revision, previous_key, next_key }) =>
            key@ == "next"@ && revision == i64::MAX && previous_key@ == "previous"@ && next_key@ == "next"@,
        _ => false,
    };
    assert(exact && concrete && refused is Conflict && overflow is RevisionOutOfRange); // checks binding_save_plan_rule with binding_fence_cases::check_binding_save_plan in binding_documents::binding_save_documents_pin_schema_fence_and_retained_key_order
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

pub fn check_recovery_runtime(
    prior: Option<RecoveryRuntime<'_>>, observed: Option<RecoveryRuntime<'_>>,
) {
    let actual = recovery_runtime_matches(prior, observed);
    let runtime = RecoveryRuntime {
        boot_id: Some("boot"), id: "runtime", version: "1", provision_generation: Some(7), bound_at: "time",
    };
    let same = recovery_runtime_matches(Some(runtime), Some(runtime));
    let changed = recovery_runtime_matches(Some(runtime), Some(RecoveryRuntime { boot_id: None, ..runtime }));
    let ghost exact = match (prior, observed) {
        (None, None) => true,
        (Some(old), Some(new)) => {
            let same_boot = match (old.boot_id, new.boot_id) {
                (None, None) => true,
                (Some(old), Some(new)) => old@ == new@,
                _ => false,
            };
            same_boot && old.id@ == new.id@ && old.version@ == new.version@
                && old.provision_generation == new.provision_generation && old.bound_at@ == new.bound_at@
        },
        _ => false,
    };
    assert(actual == exact && same && !changed); // checks recovery_runtime_match_rule with binding_fence_cases::check_recovery_runtime in binding_recovery::binding_recovery_fences_every_present_sandbox_authority_field
}

pub fn check_recovery_credential(
    prior: Option<RecoveryCredential<'_>>, observed: Option<RecoveryCredential<'_>>,
) {
    let matches = recovery_credential_matches(prior, observed);
    let retained = RecoveryCredential {
        generation: 3, key_id: "key", state_version: 1, issued_at: "start",
        expires_at: "end", grant_fingerprint: "grant",
    };
    let same = recovery_credential_matches(Some(retained), Some(retained));
    let advanced = recovery_credential_matches(
        Some(retained), Some(RecoveryCredential { state_version: 2, ..retained }),
    );
    let ghost exact = match (prior, observed) {
        (None, None) => true,
        (Some(old), Some(new)) => old.generation == new.generation && old.key_id@ == new.key_id@
            && old.state_version == new.state_version && old.issued_at@ == new.issued_at@
            && old.expires_at@ == new.expires_at@ && old.grant_fingerprint@ == new.grant_fingerprint@,
        _ => false,
    };
    assert(matches == exact && same && !advanced); // checks recovery_credential_match_rule with binding_fence_cases::check_recovery_credential in binding_recovery::binding_recovery_fences_every_present_sandbox_authority_field
}

pub fn check_sandbox_recovery_plan(
    prior: Option<SandboxRecoveryAuthority<'_>>, observed: SandboxRecoveryAuthority<'_>,
) {
    let actual = sandbox_recovery_plan(prior, observed);
    let authority = SandboxRecoveryAuthority { runtime: None, generation_high_water: 3, credential: None };
    let first = sandbox_recovery_plan(None, authority);
    let keep = sandbox_recovery_plan(Some(authority), authority);
    let changed = sandbox_recovery_plan(
        Some(authority), SandboxRecoveryAuthority { generation_high_water: 4, ..authority },
    );
    let ghost consequences = match prior {
        None => actual is Capture,
        Some(saved) => !(actual is Capture)
            && (saved.generation_high_water != observed.generation_high_water ==> actual is Refuse),
    };
    assert(consequences && first is Capture && keep is Keep && changed is Refuse); // checks sandbox_recovery_plan_rule with binding_fence_cases::check_sandbox_recovery_plan in binding_recovery::binding_recovery_keeps_the_first_sandbox_authority
}

pub fn check_recovery_agent_profiles(
    previous: &[RecoveryAgentProfile<'_>], incoming: &[RecoveryAgentProfile<'_>],
) {
    let matches = recovery_agent_profiles_match(previous, incoming);
    let old = RecoveryAgentProfile { id: "agent", revision: 9 };
    let original = [old];
    let advanced = [RecoveryAgentProfile { revision: 10, ..old }];
    let same = recovery_agent_profiles_match(&original, &original);
    let refused = recovery_agent_profiles_match(&original, &advanced);
    let ghost exact = previous.len() == incoming.len()
        && forall |i: int| 0 <= i < previous.len() ==> {
            let prior = #[trigger] previous@[i];
            let next = incoming@[i];
            prior.id@ == next.id@ && prior.revision == next.revision
        };
    assert(matches == exact && same && !refused); // checks recovery_agent_profiles_rule with binding_fence_cases::check_recovery_agent_profiles in binding_recovery::binding_recovery_keeps_the_first_workspace_authority
}

pub fn check_workspace_recovery_plan(
    prior: Option<WorkspaceRecoveryAuthority<'_>>, observed: WorkspaceRecoveryAuthority<'_>,
) {
    let actual = workspace_recovery_plan(prior, observed);
    let manual = [Some("manual"), None];
    let location = [Some("directory"), Some("home"), None, None];
    let source = [Some("empty"), None, None, None];
    let no_commands = [];
    let added_command = [Some("true")];
    let no_profiles = [];
    let workspace = WorkspaceRecoveryAuthority {
        origin: &manual, origin_index: None, profile_id: "profile", profile_revision: 2,
        profile_digest: "digest", profile_name: "home", profile_location: &location,
        setup_commands: &no_commands, agent_profiles: &no_profiles, path: "/home",
        source: &source, resolved_commit: None,
    };
    let initial = workspace_recovery_plan(None, workspace);
    let same = workspace_recovery_plan(Some(workspace), workspace);
    let different = workspace_recovery_plan(
        Some(workspace), WorkspaceRecoveryAuthority { setup_commands: &added_command, ..workspace },
    );
    let ghost exact = match prior {
        None => actual is Capture,
        Some(old) => !(actual is Capture)
            && (actual is Keep ==> old.profile_id@ == observed.profile_id@
                && old.profile_revision == observed.profile_revision
                && old.setup_commands.len() == observed.setup_commands.len()
                && old.path@ == observed.path@),
    };
    assert(exact && initial is Capture && same is Keep && different is Refuse); // checks workspace_recovery_plan_rule with binding_fence_cases::check_workspace_recovery_plan in binding_recovery::binding_recovery_keeps_the_first_workspace_authority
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

pub fn check_parent_fence(id: &str, revision: u64, schema: i64) {
    let actual = parent_fence(id, revision, schema);
    let exact = parent_fence("binding-one", 7, 11);
    let refused = parent_fence("binding-one", 9_223_372_036_854_775_808, 11);
    let ghost exact_projection = match actual {
        Ok(plan) => plan.id@ == id@ && plan.expected_revision as int == revision as int
            && plan.schema_version == schema && plan.advance == 1,
        Err(message) => revision > 9_223_372_036_854_775_807u64
            && message@ == "binding version exceeds the BSON integer range"@,
    };
    assert(exact_projection
        && (exact matches Ok(plan) && plan.id@ == "binding-one"@ && plan.expected_revision == 7
            && plan.schema_version == 11 && plan.advance == 1)
        && (refused matches Err(message)
            && message@ == "binding version exceeds the BSON integer range"@)); // checks parent_fence_rule with binding_fence_cases::check_parent_fence in binding_documents::binding_conversation_write_pins_admission_and_revision_fence
}

pub fn check_conversation_address(binding: &str, generation: u64, conversation: &str) {
    let (parent, revision, child) = conversation_address(binding, generation, conversation);
    let expected = conversation_address("binding-one", 700, "chat-one");
    let other = conversation_address("chat-one", 700, "binding-one");
    assert(parent@ == binding@ && revision == generation && child@ == conversation@
        && expected.0@ == "binding-one"@ && expected.1 == 700 && expected.2@ == "chat-one"@
        && expected.0@ != other.0@ && expected.2@ != other.2@); // checks conversation_address_rule with binding_fence_cases::check_conversation_address in binding_documents::binding_conversation_document_preserves_exact_partition_identity
}

pub fn check_conversation_agent_filter(verified: bool, binding: &str, generation: u64, agent: &str) {
    let actual = conversation_agent_filter(verified, binding, generation, agent);
    let accepted = conversation_agent_filter(true, "binding-one", 3, "agent-one");
    let unverified = conversation_agent_filter(false, "binding-one", u64::MAX, "agent-one");
    let overflow = conversation_agent_filter(true, "binding-one", u64::MAX, "agent-one");
    let ghost exact = match actual {
        Ok((parent, signed, selected)) => verified && parent@ == binding@ && selected@ == agent@
            && signed as int == generation as int,
        Err(ConversationFilterError::Index(reason)) => !verified
            && reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        Err(ConversationFilterError::Generation) => verified && generation > 9_223_372_036_854_775_807u64,
        _ => false,
    };
    assert(exact && (accepted matches Ok((parent, 3, selected))
        && parent@ == "binding-one"@ && selected@ == "agent-one"@)
        && (unverified matches Err(ConversationFilterError::Index(reason))
            && reason@ == "binding uniqueness is unverified; prepare schema and restart"@)
        && (overflow matches Err(ConversationFilterError::Generation))); // checks conversation_agent_filter_rule with binding_fence_cases::check_conversation_agent_filter in binding_documents::binding_conversation_reads_refuse_invalid_limits_before_generation
}

pub fn check_conversation_page_filter(binding: &str, generation: u64, after: Option<&str>, limit: u16) {
    let actual = conversation_page_filter(binding, generation, after, limit);
    let page = conversation_page_filter("binding-one", 7, Some("previous"), 200);
    let head = conversation_page_filter("binding-one", 8, None, 1);
    let invalid = conversation_page_filter("binding-one", u64::MAX, None, 201);
    let overflow = conversation_page_filter("binding-one", u64::MAX, None, 200);
    let ghost exact = match actual {
        Ok(page) => 1 <= limit <= 200 && page.limit == limit as i64 && page.binding@ == binding@
            && page.generation as int == generation as int
            && (match (page.after, after) {
                (Some(returned), Some(requested)) => returned@ == requested@,
                (None, None) => true,
                _ => false,
            }),
        Err(ConversationFilterError::Limit(reason)) => (limit < 1 || limit > 200)
            && reason@ == "binding page limit must be between 1 and 200"@,
        Err(ConversationFilterError::Generation) => 1 <= limit <= 200
            && generation > 9_223_372_036_854_775_807u64,
        _ => false,
    };
    assert(exact && (page matches Ok(page)
        && page.binding@ == "binding-one"@ && page.generation == 7 && page.limit == 200
        && (page.after matches Some(cursor) && cursor@ == "previous"@))
        && (head matches Ok(head) && head.after is None && head.limit == 1)
        && (invalid matches Err(ConversationFilterError::Limit(reason))
            && reason@ == "binding page limit must be between 1 and 200"@)
        && (overflow matches Err(ConversationFilterError::Generation))); // checks conversation_page_filter_rule with binding_fence_cases::check_conversation_page_filter in binding_documents::binding_conversation_reads_refuse_invalid_limits_before_generation
}

pub fn check_association_scope(owner: &str, agent: &str, access: AssociationAccess) {
    let actual = association_scope(owner, agent, access);
    let page = association_scope("manager", "agent", AssociationAccess::Page(Some("prev")));
    let tool = association_scope("manager", "agent", AssociationAccess::Tool);
    let ghost correct_cursor = match (access, actual.after) {
        (AssociationAccess::Page(Some(requested)), Some(returned)) => requested@ == returned@,
        (AssociationAccess::Page(None), None) | (AssociationAccess::Tool, None) => true,
        _ => false,
    };
    assert(actual.owner@ == owner@ && actual.agent@ == agent@ && correct_cursor
        && actual.exclude_borrowed == (access is Tool)
        && !page.exclude_borrowed && (page.after matches Some(cursor) && cursor@ == "prev"@)
        && tool.exclude_borrowed && tool.after is None); // checks association_scope_rule with binding_fence_cases::check_association_scope in binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
}

pub fn check_tool_generation_scope(binding: &str, generation: u64, agent: &str) {
    let actual = tool_generation_scope(binding, generation, agent);
    let exact = tool_generation_scope("binding", 7, "agent");
    let overflow = tool_generation_scope("binding", u64::MAX, "agent");
    assert((match actual {
        None => generation > 9_223_372_036_854_775_807u64,
        Some((parent, signed, selected)) => parent@ == binding@ && selected@ == agent@
            && signed as int == generation as int,
    }) && (exact matches Some((parent, 7, selected)) && parent@ == "binding"@ && selected@ == "agent"@)
        && overflow is None); // checks tool_generation_scope_rule with binding_fence_cases::check_tool_generation_scope in binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
}

pub fn check_association_scan_limit(limit: u16) {
    let actual = association_scan_limit(limit);
    let one = association_scan_limit(1);
    let maximum = association_scan_limit(u16::MAX);
    assert(actual as int == limit as int + 1 && one == 2 && maximum == 65_536); // checks association_scan_limit_rule with binding_fence_cases::check_association_scan_limit in binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
}

pub fn check_association_parent(parent: Option<u32>) {
    let actual = association_parent(parent);
    let retained = association_parent(Some(7u32));
    let missing = association_parent(None::<u32>);
    assert( // checks association_parent_rule with binding_fence_cases::check_association_parent in binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
        (match (parent, actual) {
            (Some(available), Ok(found)) => available == found,
            (None, Err(reason)) => reason@ == "provider association parent is missing"@,
            _ => false,
        }) && retained == Ok(7u32)
        && (missing matches Err(reason) && reason@ == "provider association parent is missing"@)
    );
}

pub fn check_conversation_authority_read(parent: &str, child_binding: &str, child_id: &str) {
    use cma_gateway::binding_fence_rules::{conversation_authority_read, ConversationAuthorityInput};
    let input = ConversationAuthorityInput {
        authority: 5u8, parent: (parent, 71), child: (child_binding, 31, child_id),
    };
    let plan = conversation_authority_read(Some(input), true);
    let refused = conversation_authority_read(Some(ConversationAuthorityInput {
        authority: 5u8, parent: (parent, 71), child: (child_binding, 31, child_id),
    }), false);
    let absent = conversation_authority_read::<u8>(None, false);
    let ghost exact = match &plan {
        Ok(Some(plan)) => plan.authority == 5u8
            && plan.parent.0@ == "_id"@ && plan.parent.1@ == parent@ && plan.parent.2 == 71
            && plan.child.0@ == "_id"@ && plan.child.1@ == child_binding@
            && plan.child.2 == 31 && plan.child.3@ == child_id@,
        _ => false,
    };
    let ghost refused_exactly = match refused {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    assert( // checks conversation_authority_read_rule with binding_fence_cases::check_conversation_authority_read in binding_documents::conversation_authority_checks_original_records_after_the_parent_fence
        absent == Ok(None) && refused_exactly && exact
    );
}

pub fn check_conversation_authority_row(observed: Option<u16>) {
    use cma_gateway::binding_fence_rules::conversation_authority_row;
    let actual = conversation_authority_row(observed, 13u8);
    let ghost expected = match observed { Some(row) => Ok(row), None => Err(13u8) };
    let retained = conversation_authority_row(Some(17u16), 13u8);
    let missing = conversation_authority_row(None::<u16>, 13u8);
    assert( // checks conversation_authority_row_rule with binding_fence_cases::check_conversation_authority_row in binding_documents::conversation_authority_checks_original_records_after_the_parent_fence
        actual == expected && retained == Ok(17u16) && missing == Err(13u8)
    );
}

}
