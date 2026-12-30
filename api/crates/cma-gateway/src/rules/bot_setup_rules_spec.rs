use super::audit::field_text;
use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn setup_response_rule(status: u16, result: SetupResponse) -> bool {
    let auth_refused = status == 401 || status == 403;
    let has_payload = 200 <= status < 300;
    (result is Forbidden) == auth_refused && (result is Decode) == has_payload
}

pub open spec fn setup_read_budget_rule(received: usize, chunk: usize, result: bool) -> bool {
    result == (received as int + chunk as int <= 1048576)
}

pub open spec fn setup_notification_rule(actor: Option<&str>, kind: Option<&str>, event: Option<&str>, result: bool) -> bool {
    let names = (
        field_text(actor),
        field_text(kind),
        field_text(event),
    );
    result == (names == (Some("system"@), Some("event"@), Some("gateway.connection.ready"@)))
}

pub open spec fn admitted_setup_binding_rule(configured: &str, actor: &str, stored: &str, result: bool) -> bool {
    result == (configured@ == actor@ && actor@ == stored@)
}

pub open spec fn admitted_setup_event_rule(
    expected: SetupEventEvidence, observed: SetupEventEvidence,
    actor_kind: Option<&str>, activity_kind: Option<&str>, event_kind: Option<&str>, result: bool,
) -> bool {
    let actor_tags = (field_text(actor_kind), field_text(activity_kind), field_text(event_kind));
    result == (
        (observed.reference@, observed.channel@, observed.conversation@, observed.event@)
            == (expected.reference@, expected.channel@, expected.conversation@, expected.event@)
        && field_text(observed.actor) == field_text(expected.actor)
        && field_text(observed.platform) == field_text(expected.platform)
        && (actor_tags.0 == Some("human"@)
            || actor_tags == (Some("system"@), Some("event"@), Some("gateway.connection.ready"@)))
    )
}

pub open spec fn setup_input_rule(
    kind: Option<&str>, text: Option<&str>, name: Option<&str>, arguments: Option<&str>,
    block: Option<&str>, action: Option<&str>, result: SetupInputPlan,
) -> bool {
    let tag = field_text(kind);
    let absent_fields = tag == Some("command"@) && name is None
        || tag == Some("interaction"@) && (block is None || action is None);
    match result {
        SetupInputPlan::Message(value) => tag == Some("message"@)
            && value@ == field_text(text).unwrap_or(""@),
        SetupInputPlan::Command(command, args) => tag == Some("command"@)
            && field_text(name) == Some(command@)
            && args@ == field_text(arguments).unwrap_or(""@),
        SetupInputPlan::Notification => tag == Some("event"@),
        SetupInputPlan::Interaction(block_id, action_id) => tag == Some("interaction"@)
            && field_text(block) == Some(block_id@)
            && field_text(action) == Some(action_id@),
        SetupInputPlan::Forbidden => absent_fields,
        SetupInputPlan::Invalid => !set![Some("message"@), Some("command"@), Some("event"@), Some("interaction"@)].contains(tag),
    }
}

pub open spec fn setup_context_rule(binding: &str, observed: &str, verified: bool, platform: Option<&str>, result: bool) -> bool {
    let valid_platform = match platform {
        Some(value) => 1 <= value.spec_bytes().len() <= 32,
        None => false,
    };
    result == (binding@ == observed@ && verified && valid_platform)
}

pub open spec fn setup_actor_rule(
    actor_kind: Option<&str>, activity_kind: Option<&str>, event_kind: Option<&str>,
    actor: Option<&str>, conversation: Option<&str>, result: SetupActor,
) -> bool {
    let tags = (field_text(actor_kind), field_text(activity_kind), field_text(event_kind));
    let supported = tags.0 == Some("human"@)
        || tags == (Some("system"@), Some("event"@), Some("gateway.connection.ready"@));
    let present = match actor {
        Some(id) if id@ != ""@ => Some(id@),
        _ => None,
    };
    let private = field_text(conversation) == Some("private"@);
    match result {
        SetupActor::Admitted(id) => supported && present == Some(id@) && private,
        SetupActor::ActorKind => !supported,
        SetupActor::ActorId => supported && present is None,
        SetupActor::Conversation => supported && present is Some && !private,
    }
}

pub open spec fn event_reference_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z'
        || set![b'.', b'-', b'_'].contains(byte)
}

pub open spec fn setup_reference_rule(configured: &str, binding: &str, reference: Seq<u8>, result: bool) -> bool {
    let prefix = seq![b'c', b'm', b'a', b'e', b'g', b'1', b'.', b'e', b'v', b'.'];
    result == (configured@ == binding@ && reference.len() <= 4096
        && super::provider_keys::key_prefix_at(reference, 0, prefix)
        && forall |index: int| 0 <= index < reference.len() ==> event_reference_byte(#[trigger] reference[index]))
}

pub open spec fn setup_configuration_rule(managed: bool, agents: usize, workspaces: usize, result: Result<(), &'static str>) -> bool {
    let single = agents == 0 && workspaces == 0;
    match result {
        Ok(()) => managed && single,
        Err(reason) => (!managed && reason@ == "Bot setup currently requires managed model access."@)
            || (managed && !single && reason@ == "Configure the Agent, Workspace and Sandbox in this setup; embedded references to other profiles are not accepted."@),
    }
}

pub open spec fn default_profile_reads_rule<A, W, S>(
    agent: (&A, u32), workspace: (&W, u32), sandbox: (&S, u32),
    result: DefaultProfileReads<A, W, S>,
) -> bool {
    result.agent == agent && result.workspace == workspace && result.sandbox == sandbox
}

pub open spec fn default_linked_hierarchy_rule<A, W>(agents: Seq<A>, workspaces: Seq<W>) -> bool {
    agents.len() + workspaces.len() == 0
}

}
