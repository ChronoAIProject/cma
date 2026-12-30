use cma_gateway::bot_setup_rules::*;
use vstd::prelude::*;
use vstd::string::{is_ascii, is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_setup_response(status: u16) {
    let actual = setup_response(status);
    let first = setup_response(200);
    let last = setup_response(299);
    let redirect = setup_response(300);
    let unauthorized = setup_response(401);
    let forbidden = setup_response(403);
    let absent = setup_response(404);
    assert(((actual is Forbidden) == (status == 401 || status == 403)) && ((actual is Decode) == (200 <= status < 300)) && first is Decode && last is Decode && redirect is Unavailable && unauthorized is Forbidden && forbidden is Forbidden && absent is Unavailable); // checks setup_response_rule with setup_cases::check_setup_response in bot_setup::setup_transport_enforces_status_and_exact_stream_budget
}

pub fn check_setup_read_budget(received: usize, chunk: usize) {
    let actual = setup_read_budget(received, chunk);
    let exact = setup_read_budget(1_048_575, 1);
    let over = setup_read_budget(1_048_576, 1);
    let overflow = setup_read_budget(usize::MAX, 1);
    assert(actual == (received as int + chunk as int <= 1_048_576) && exact && !over && !overflow); // checks setup_read_budget_rule with setup_cases::check_setup_read_budget in bot_setup::setup_transport_enforces_status_and_exact_stream_budget
}

pub fn check_setup_notification(kind: Option<&str>) {
    let actual = setup_notification(Some("system"), kind, Some("gateway.connection.ready"));
    let ready = setup_notification(Some("system"), Some("event"), Some("gateway.connection.ready"));
    let wrong_actor = setup_notification(Some("human"), Some("event"), Some("gateway.connection.ready"));
    let missing_event = setup_notification(Some("system"), Some("event"), None);
    proof {
        reveal_strlit("system");
        reveal_strlit("human");
        reveal_strlit("event");
    }
    let ghost event_kind = match kind { Some(value) => value@ == "event"@, None => false };
    assert(actual == event_kind && ready && !wrong_actor && !missing_event); // checks setup_notification_rule with setup_cases::check_setup_notification in bot_setup::setup_notification_and_consent_use_exact_wire_values
}

pub fn check_setup_input() {
    let command = setup_input_plan(Some("command"), None, Some("create"), Some("  one  "), None, None);
    let invalid = setup_input_plan(Some("command"), None, None, Some("start"), None, None);
    let interaction = setup_input_plan(Some("interaction"), None, None, None, Some("block"), Some("action"));
    let notification = setup_input_plan(Some("event"), Some("start"), None, None, None, None);
    let ghost command_exact = match command {
        SetupInputPlan::Command(name, args) => name@ == "create"@ && args@ == "  one  "@,
        _ => false,
    };
    let ghost interaction_exact = match interaction {
        SetupInputPlan::Interaction(block, action) => block@ == "block"@ && action@ == "action"@,
        _ => false,
    };
    proof {
        reveal_strlit("command");
        reveal_strlit("interaction");
        reveal_strlit("event");
    }
    assert(command_exact && interaction_exact && invalid is Forbidden && notification is Notification); // checks setup_input_rule with setup_cases::check_setup_input in bot_setup::setup_notification_and_consent_use_exact_wire_values
}

pub fn check_setup_context(binding: &str, platform: &str) {
    let actual = setup_context_allowed(binding, binding, true, Some(platform));
    let allowed = setup_context_allowed(binding, binding, true, Some("telegram"));
    let unknown = setup_context_allowed(binding, binding, true, None);
    let unverified = setup_context_allowed(binding, binding, false, Some("telegram"));
    let wrong = setup_context_allowed("one", "two", true, Some("telegram"));
    let too_long = setup_context_allowed(binding, binding, true, Some("123456789012345678901234567890123"));
    proof {
        reveal_strlit("telegram");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("123456789012345678901234567890123");
        assert(is_ascii("telegram"));
        is_ascii_spec_bytes("telegram");
        assert("telegram".spec_bytes().len() == 8);
        assert(is_ascii("123456789012345678901234567890123"));
        is_ascii_spec_bytes("123456789012345678901234567890123");
        assert("123456789012345678901234567890123".spec_bytes().len() == 33);
    }
    assert(actual == (1 <= platform.spec_bytes().len() <= 32) && allowed && !unknown && !unverified && !wrong && !too_long); // checks setup_context_rule with setup_cases::check_setup_context in bot_setup::setup_event_verification_preserves_scope_precedence_and_retained_snapshot
}

pub fn check_setup_actor(
    kind: Option<&str>, activity: Option<&str>, event: Option<&str>,
    actor: Option<&str>, conversation: Option<&str>,
) {
    let actual = setup_actor(kind, activity, event, actor, conversation);
    let human = setup_actor(Some("human"), None, None, Some("fixture"), Some("private"));
    let notice = setup_actor(Some("system"), Some("event"), Some("gateway.connection.ready"),
        Some("fixture"), Some("private"));
    let forged = setup_actor(Some("bot"), Some("event"), Some("gateway.connection.ready"),
        Some("fixture"), Some("private"));
    let refused_kind = setup_actor(Some("system"), Some("event"), Some("other"), Some(""), Some("group"));
    let refused_id = setup_actor(Some("human"), None, None, Some(""), Some("group"));
    let refused_channel = setup_actor(Some("human"), None, None, Some("fixture"), Some("group"));
    proof {
        reveal_strlit("human");
        reveal_strlit("system");
        reveal_strlit("bot");
        reveal_strlit("event");
        reveal_strlit("gateway.connection.ready");
        reveal_strlit("other");
        reveal_strlit("private");
        reveal_strlit("group");
        reveal_strlit("fixture");
        reveal_strlit("");
    }
    let ghost admitted = match (human, notice) {
        (SetupActor::Admitted(a), SetupActor::Admitted(b)) => a@ == "fixture"@ && b@ == "fixture"@,
        _ => false,
    };
    let ghost agrees = match actual {
        SetupActor::Admitted(id) => match actor {
            Some(value) => id@ == value@,
            None => false,
        },
        _ => true,
    };
    assert(admitted && agrees && forged is ActorKind && refused_kind is ActorKind && refused_id is ActorId && refused_channel is Conversation); // checks setup_actor_rule with setup_cases::check_setup_actor in bot_setup::setup_event_verification_preserves_scope_precedence_and_retained_snapshot
}

pub fn check_setup_reference() {
    let valid: &[u8] = &[b'c', b'm', b'a', b'e', b'g', b'1', b'.', b'e', b'v', b'.'];
    let wrong: &[u8] = &[b'c', b'm', b'a', b'e', b'g', b'1', b'.', b'e', b'v', b'.', b'/'];
    let accepts = setup_reference("fixture", "fixture", valid);
    let refuses = setup_reference("fixture", "fixture", wrong);
    let foreign = setup_reference("fixture", "foreign", valid);
    proof {
        reveal_strlit("fixture");
        reveal_strlit("foreign");
        assert(valid@ =~= seq![b'c', b'm', b'a', b'e', b'g', b'1', b'.', b'e', b'v', b'.']);
        assert(wrong@ =~= seq![b'c', b'm', b'a', b'e', b'g', b'1', b'.', b'e', b'v', b'.', b'/']);
    }
    assert(accepts && !refuses && !foreign); // checks setup_reference_rule with setup_cases::check_setup_reference in bot_setup::setup_event_verification_preserves_scope_precedence_and_retained_snapshot
}

pub fn check_setup_configuration(agents: usize, workspaces: usize) {
    let valid = setup_configuration_policy(true, 0, 0);
    let embedded_agent = setup_configuration_policy(true, 1, 0);
    let embedded_workspace = setup_configuration_policy(true, 0, 1);
    let unmanaged = setup_configuration_policy(false, agents, workspaces);
    let ghost agent_exact = match embedded_agent {
        Err(reason) => reason@ == "Configure the Agent, Workspace and Sandbox in this setup; embedded references to other profiles are not accepted."@,
        _ => false,
    };
    let ghost workspace_exact = match embedded_workspace {
        Err(reason) => reason@ == "Configure the Agent, Workspace and Sandbox in this setup; embedded references to other profiles are not accepted."@,
        _ => false,
    };
    let ghost model_exact = match unmanaged {
        Err(reason) => reason@ == "Bot setup currently requires managed model access."@,
        _ => false,
    };
    assert(valid is Ok && agent_exact && workspace_exact && model_exact); // checks setup_configuration_rule with setup_cases::check_setup_configuration in bot_setup::setup_configuration_preserves_profile_and_managed_access_precedence
}

pub fn check_admitted_setup_binding(configured: &str, actor: &str, stored: &str) {
    let actual = admitted_setup_binding(configured, actor, stored);
    let agreed = admitted_setup_binding("binding", "binding", "binding");
    let foreign_actor = admitted_setup_binding("binding", "other", "binding");
    let stored_elsewhere = admitted_setup_binding("binding", "binding", "other");
    proof {
        reveal_strlit("binding");
        reveal_strlit("other");
    }
    assert((actual == (configured@ == stored@ && actor@ == stored@)) && agreed && !foreign_actor && !stored_elsewhere); // checks admitted_setup_binding_rule with setup_cases::check_admitted_setup_binding in bot_setup::setup_admitted_event_requires_exact_retained_evidence
}

pub fn check_admitted_setup_event(
    expected: SetupEventEvidence,
    observed: SetupEventEvidence,
    actor_kind: Option<&str>,
    activity_kind: Option<&str>,
    event_kind: Option<&str>,
) {
    let actual = admitted_setup_event(expected, observed, actor_kind, activity_kind, event_kind);
    let evidence = SetupEventEvidence {
        reference: "event-ref",
        channel: "channel",
        conversation: "conversation",
        event: "event",
        actor: Some("actor"),
        platform: Some("telegram"),
    };
    let wrong_platform = SetupEventEvidence {
        platform: Some("other"),
        ..evidence
    };
    let human = admitted_setup_event(evidence, evidence, Some("human"), None, None);
    let ready = admitted_setup_event(evidence, evidence, Some("system"), Some("event"), Some("gateway.connection.ready"));
    let system = admitted_setup_event(evidence, evidence, Some("system"), Some("event"), Some("other"));
    let foreign = admitted_setup_event(evidence, wrong_platform, Some("human"), None, None);
    proof {
        reveal_strlit("system");
        reveal_strlit("human");
        reveal_strlit("gateway.connection.ready");
        reveal_strlit("other");
        reveal_strlit("telegram");
    }
    let ghost preserves_context = observed.reference@ == expected.reference@
        && observed.channel@ == expected.channel@
        && observed.conversation@ == expected.conversation@
        && observed.event@ == expected.event@;
    assert((actual ==> preserves_context) && human && ready && !system && !foreign); // checks admitted_setup_event_rule with setup_cases::check_admitted_setup_event in bot_setup::setup_admitted_event_requires_exact_retained_evidence
}

pub fn check_default_profile_reads(agent: (&u32, u32), workspace: (&u32, u32), sandbox: (&u32, u32)) {
    let actual = default_profile_reads(agent, workspace, sandbox);
    let accepted = default_profile_reads((&20u32, 2), (&30u32, 3), (&40u32, 4));
    let wrong_workspace = default_profile_reads((&20u32, 2), (&30u32, 8), (&40u32, 4));
    assert(*actual.agent.0 == *agent.0 && actual.agent.1 == agent.1
        && *actual.workspace.0 == *workspace.0 && actual.workspace.1 == workspace.1
        && *actual.sandbox.0 == *sandbox.0 && actual.sandbox.1 == sandbox.1
        && *accepted.agent.0 == 20 && accepted.agent.1 == 2
        && *accepted.workspace.0 == 30 && accepted.workspace.1 == 3
        && *accepted.sandbox.0 == 40 && accepted.sandbox.1 == 4
        && wrong_workspace.workspace.1 != accepted.workspace.1); // checks default_profile_reads_rule with bot_setup_cases::check_default_profile_reads in bot_setup::setup_defaults_read_the_pinned_revisions_and_clear_nested_profiles
}

pub fn check_default_linked_hierarchy(agents: &mut Vec<u32>, workspaces: &mut Vec<u32>) {
    discard_nested_defaults(agents, workspaces);
    let mut empty = Vec::<u32>::new();
    let mut nested = Vec::<u32>::new();
    nested.push(17);
    let mut unrelated = Vec::<u32>::new();
    unrelated.push(19);
    discard_nested_defaults(&mut empty, &mut nested);
    discard_nested_defaults(&mut unrelated, &mut nested);
    assert(agents@.len() == 0 && workspaces@.len() == 0 && empty@.len() == 0
        && nested@.len() == 0 && unrelated@.len() == 0); // checks default_linked_hierarchy_rule with bot_setup_cases::check_default_linked_hierarchy in bot_setup::setup_defaults_read_the_pinned_revisions_and_clear_nested_profiles
}

}
