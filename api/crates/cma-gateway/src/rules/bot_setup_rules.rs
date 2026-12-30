//! Decide Bot setup transport bounds and authenticated notification tags.
use super::audit::field_matches;
use crate::response_rules::matches_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bot_setup_rules_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SetupResponse {
    Decode,
    Forbidden,
    Unavailable,
}

// Rule — Credential refusal is preserved, and only a successful response may be decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_response_rule(status, result)))]
pub fn setup_response(status: u16) -> SetupResponse {
    match status {
        401 | 403 => SetupResponse::Forbidden,
        200..=299 => SetupResponse::Decode,
        _ => SetupResponse::Unavailable,
    }
}

// Rule — A streamed setup response may occupy at most one MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_read_budget_rule(received, chunk, result)))]
pub fn setup_read_budget(received: usize, chunk: usize) -> bool {
    super::next_reservation(received, chunk, 1024 * 1024).is_some()
}

// Rule — Require the system actor, event activity and exact connection-ready tag together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_notification_rule(actor, kind, event, result)))]
pub fn setup_notification(actor: Option<&str>, kind: Option<&str>, event: Option<&str>) -> bool {
    matches_text(actor, "system")
        && matches_text(kind, "event")
        && matches_text(event, "gateway.connection.ready")
}

// Rule — The stored binding must be the same one named by both setup and actor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_setup_binding_rule(configured, actor, stored, result)))]
pub fn admitted_setup_binding(configured: &str, actor: &str, stored: &str) -> bool {
    stored == actor && stored == configured
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SetupEventEvidence<'a> {
    pub reference: &'a str,
    pub channel: &'a str,
    pub conversation: &'a str,
    pub event: &'a str,
    pub actor: Option<&'a str>,
    pub platform: Option<&'a str>,
}

// Rule — Retain exact sender and source evidence, permitting human and connection-ready actors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_setup_event_rule(expected, observed, actor_kind, activity_kind, event_kind, result)))]
pub fn admitted_setup_event(
    expected: SetupEventEvidence<'_>,
    observed: SetupEventEvidence<'_>,
    actor_kind: Option<&str>,
    activity_kind: Option<&str>,
    event_kind: Option<&str>,
) -> bool {
    observed.reference == expected.reference
        && observed.channel == expected.channel
        && observed.conversation == expected.conversation
        && observed.event == expected.event
        && field_matches(observed.actor, expected.actor)
        && (matches_text(actor_kind, "human")
            || setup_notification(actor_kind, activity_kind, event_kind))
        && field_matches(observed.platform, expected.platform)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SetupInputPlan<'a> {
    Message(&'a str),
    Command(&'a str, &'a str),
    Notification,
    Interaction(&'a str, &'a str),
    Forbidden,
    Invalid,
}

// Rule — Only supported setup inputs preserve user text or interaction identifiers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_input_rule(kind, text, name, arguments, block, action, result)))]
pub fn setup_input_plan<'a>(
    kind: Option<&str>,
    text: Option<&'a str>,
    name: Option<&'a str>,
    arguments: Option<&'a str>,
    block: Option<&'a str>,
    action: Option<&'a str>,
) -> SetupInputPlan<'a> {
    if matches_text(kind, "message") {
        SetupInputPlan::Message(text.unwrap_or(""))
    } else if matches_text(kind, "command") {
        match name {
            Some(name) => SetupInputPlan::Command(name, arguments.unwrap_or("")),
            None => SetupInputPlan::Forbidden,
        }
    } else if matches_text(kind, "event") {
        SetupInputPlan::Notification
    } else if matches_text(kind, "interaction") {
        match (block, action) {
            (Some(block), Some(action)) => SetupInputPlan::Interaction(block, action),
            _ => SetupInputPlan::Forbidden,
        }
    } else {
        SetupInputPlan::Invalid
    }
}

// Rule — A verified context must name the requested binding and carry a nonempty platform within the byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_context_rule(binding, observed, verified, platform, result)))]
#[allow(
    clippy::needless_as_bytes,
    reason = "Verus links the byte slice to the UTF-8 view"
)]
pub fn setup_context_allowed(
    binding: &str,
    observed: &str,
    verified: bool,
    platform: Option<&str>,
) -> bool {
    binding == observed
        && verified
        && match platform {
            Some(platform) => (1..=32).contains(&platform.as_bytes().len()),
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SetupActor<'a> {
    Admitted(&'a str),
    ActorKind,
    ActorId,
    Conversation,
}

// Rule — Actor kind and identity are checked before the private-conversation requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures setup_actor_rule(actor_kind, activity_kind, event_kind, actor, conversation, result),
))]
pub fn setup_actor<'a>(
    actor_kind: Option<&str>,
    activity_kind: Option<&str>,
    event_kind: Option<&str>,
    actor: Option<&'a str>,
    conversation: Option<&str>,
) -> SetupActor<'a> {
    if !matches_text(actor_kind, "human")
        && !setup_notification(actor_kind, activity_kind, event_kind)
    {
        return SetupActor::ActorKind;
    }
    let actor = match actor {
        Some(id) if !matches_text(Some(id), "") => id,
        _ => return SetupActor::ActorId,
    };
    if matches_text(conversation, "private") {
        SetupActor::Admitted(actor)
    } else {
        SetupActor::Conversation
    }
}

// Rule — Require the configured binding plus an exact event prefix and allowed ASCII bytes within the reference bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_reference_rule(configured, binding, reference@, result)))]
pub fn setup_reference(configured: &str, binding: &str, reference: &[u8]) -> bool {
    if configured != binding || reference.len() > 4096 {
        return false;
    }
    #[allow(
        clippy::byte_char_slices,
        reason = "Verus checks the prefix byte by byte"
    )]
    let prefix: &[u8] = &[b'c', b'm', b'a', b'e', b'g', b'1', b'.', b'e', b'v', b'.'];
    proof! { assert(prefix@ =~= seq![b'c', b'm', b'a', b'e', b'g', b'1', b'.', b'e', b'v', b'.']); }
    if super::provider_keys::key_name_field(reference, 0, prefix).is_none() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= reference.len(),
            forall |i: int| 0 <= i < index ==> event_reference_byte(#[trigger] reference@[i]),
        decreases reference.len() - index
    ))]
    while index < reference.len() {
        let byte = reference[index];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'.' | b'-' | b'_') {
            proof! { assert(exists |i: int| 0 <= i < reference.len() && !event_reference_byte(#[trigger] reference@[i])); }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Require managed access before refusing references that expand the linked hierarchy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_configuration_rule(managed, agents, workspaces, result)))]
pub fn setup_configuration_policy(
    managed: bool,
    agents: usize,
    workspaces: usize,
) -> Result<(), &'static str> {
    if !managed {
        Err("Bot setup currently requires managed model access.")
    } else if agents != 0 || workspaces != 0 {
        Err("Configure the Agent, Workspace and Sandbox in this setup; embedded references to other profiles are not accepted.")
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DefaultProfileReads<'a, A, W, S> {
    pub agent: (&'a A, u32),
    pub workspace: (&'a W, u32),
    pub sandbox: (&'a S, u32),
}

/// Read exactly the pinned revision of each of the three configured profiles.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures default_profile_reads_rule(agent, workspace, sandbox, result)))]
pub fn default_profile_reads<'a, A, W, S>(
    agent: (&'a A, u32),
    workspace: (&'a W, u32),
    sandbox: (&'a S, u32),
) -> DefaultProfileReads<'a, A, W, S> {
    DefaultProfileReads {
        agent,
        workspace,
        sandbox,
    }
}

/// A Bot setup owns just its one linked hierarchy.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures default_linked_hierarchy_rule(final(agents)@, final(workspaces)@),
))]
pub fn discard_nested_defaults<A, W>(agents: &mut Vec<A>, workspaces: &mut Vec<W>) {
    agents.clear();
    workspaces.clear();
}
