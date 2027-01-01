//! Decide whether a pinned Restart belongs to its Agent, and which relay effect came before a new Restart.
use cma_sandbox_domain::lease::LeaseObservation;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::{
    agent_control_lineage::rules::{stored_number, stored_text},
    rules::lower_hex_64,
};

/// The authority under which one effect was sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EffectOrigin<'a> {
    pub fence: u64,
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
    pub workspace: Option<&'a str>,
}

/// One pinned Restart: its request, and the attachment that opens the new relay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartEffect<'a> {
    pub operation: &'a str,
    pub write_fence: u64,
    pub origin: EffectOrigin<'a>,
    pub key: &'a str,
    pub slot: &'a str,
    pub conversation: &'a str,
    pub payload: &'a str,
    pub attachment_key: &'a str,
    pub attachment_slot: &'a str,
    pub attachment_request: &'a str,
    pub resume: Option<&'a str>,
    pub stream: Option<u128>,
}

/// The Agent that an effect must name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EffectAgent<'a> {
    pub id: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub created: &'a str,
    pub conversation: Option<&'a str>,
}

/// The Stop that a new Restart follows, with the conversation that it kept.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoppedRuntime<'a> {
    pub fence: u64,
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
    pub conversation: &'a str,
}

/// The place in which an Agent was opened.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OpenPlace<'a> {
    pub path: &'a str,
    pub branch: &'a str,
    pub base: &'a str,
}

/// The stored witness of the first open. A field of another type is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OpenWitness<'a> {
    pub operation: &'a str,
    pub fence: Option<i64>,
    pub created: Option<&'a str>,
    pub request: Option<&'a str>,
    pub origin: EffectOrigin<'a>,
    pub proof: OpenProof<'a>,
}

/// What the runtime confirmed about the first open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OpenProof<'a> {
    pub agent: &'a str,
    pub key: &'a str,
    pub request: &'a str,
    pub authority: u64,
    pub conversation: &'a str,
    pub place: OpenPlace<'a>,
}

/// The effect that opened the relay before the new Restart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelayEffect<'a> {
    pub key: &'a str,
    pub request: &'a str,
}

// Rule — An effect ran on the stopped runtime only with a set fence, the same Sandbox, generation, home and boot, and the Workspace of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_rule(origin, stop, workspace, result)))]
pub fn origin_matches(
    origin: &EffectOrigin<'_>,
    stop: &StoppedRuntime<'_>,
    workspace: &str,
) -> bool {
    origin.fence > 0
        && origin.sandbox == stop.sandbox
        && origin.generation == stop.generation
        && origin.home == stop.home
        && origin.boot == stop.boot
        && stored_text(origin.workspace, workspace)
}

// Rule — A Restart reopens one conversation of one Agent under one effect key, and both stored digests are the computed ones.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires sealed.requires(()),
        forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
    ensures reopen_rule(effect, key, agent, conversation, digest, sealed, result),
))]
pub fn reopen_matches<F: FnOnce() -> bool>(
    effect: &RestartEffect<'_>,
    key: &str,
    agent: &str,
    conversation: &str,
    digest: Option<&str>,
    sealed: F,
) -> bool {
    effect.key == key
        && effect.slot == agent
        && effect.conversation == conversation
        && effect.attachment_key == key
        && effect.attachment_slot == agent
        && stored_text(effect.resume, conversation)
        && stored_text(digest, effect.payload)
        && sealed()
}

// Rule — A pinned Restart belongs to the running operation at its original fence, to its Agent, and to no empty output stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires sealed.requires(()),
        forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
    ensures dispatch_rule(effect, lease, agent, key, digest, sealed, result),
))]
pub fn dispatch_matches<F: FnOnce() -> bool>(
    effect: &RestartEffect<'_>,
    lease: &LeaseObservation<'_>,
    agent: &EffectAgent<'_>,
    key: &str,
    digest: Option<&str>,
    sealed: F,
) -> bool {
    let streamed = match effect.stream {
        Some(stream) => stream != 0,
        None => true,
    };
    let held = effect.operation == lease.id
        && effect.write_fence >= lease.origin
        && effect.write_fence <= lease.fence
        && effect.origin.fence == lease.origin
        && effect.origin.sandbox == agent.sandbox
        && stored_text(effect.origin.workspace, agent.workspace);
    match agent.conversation {
        Some(conversation) => {
            held && streamed && reopen_matches(effect, key, agent.id, conversation, digest, sealed)
        }
        None => false,
    }
}

// Rule — A settled Restart opened the last relay only when it ran on the stopped runtime before that Stop, and its receipt proves it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires sealed.requires(()), proved.requires(()),
        forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] proved.ensures((), yes) && proved.ensures((), !yes)),
    ensures settled_restart_rule(effect, finality, stop, agent, key, digest, sealed, proved, result),
))]
pub fn settled_restart<'a, F: FnOnce() -> bool, G: FnOnce() -> bool>(
    effect: &RestartEffect<'a>,
    finality: &EffectOrigin<'_>,
    stop: &StoppedRuntime<'_>,
    agent: &EffectAgent<'_>,
    key: &str,
    digest: Option<&str>,
    sealed: F,
    proved: G,
) -> Option<RelayEffect<'a>> {
    let earlier = origin_matches(finality, stop, agent.workspace)
        && origin_matches(&effect.origin, stop, agent.workspace)
        && finality.fence == effect.origin.fence
        && effect.write_fence < stop.fence
        && !effect.operation.is_empty();
    if earlier
        && reopen_matches(effect, key, agent.id, stop.conversation, digest, sealed)
        && proved()
    {
        Some(RelayEffect {
            key: effect.key,
            request: effect.attachment_request,
        })
    } else {
        None
    }
}

// Rule — The first open is the last relay only when its witness, its proof, the Worktree and the stopped runtime agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_open_rule(witness, stop, agent, place, key, result)))]
pub fn first_open<'a>(
    witness: &OpenWitness<'a>,
    stop: &StoppedRuntime<'_>,
    agent: &EffectAgent<'_>,
    place: &OpenPlace<'_>,
    key: &str,
) -> Option<RelayEffect<'a>> {
    let proof = &witness.proof;
    let admitted = origin_matches(&witness.origin, stop, agent.workspace)
        && !witness.operation.is_empty()
        && stored_number(witness.fence, witness.origin.fence)
        && stored_text(witness.created, agent.created)
        && proof.authority >= witness.origin.fence
        && proof.authority < stop.fence;
    let opened = proof.agent == agent.id
        && proof.key == key
        && proof.conversation == stop.conversation
        && proof.place.path == place.path
        && proof.place.branch == place.branch
        && proof.place.base == place.base
        && stored_text(witness.request, proof.request)
        && lower_hex_64(proof.request.as_bytes());
    if admitted && opened {
        Some(RelayEffect {
            key: proof.key,
            request: proof.request,
        })
    } else {
        None
    }
}

// Rule — A settled Restart answers for the last relay; the first open is asked only when none was stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires dispatch is Some ==> restarted.requires((dispatch->0,)), opened.requires(()),
        dispatch matches Some(sent) ==> forall |one: R, two: R| #[trigger] restarted.ensures((sent,), one) && #[trigger] restarted.ensures((sent,), two) ==> one == two,
        forall |one: R, two: R| #[trigger] opened.ensures((), one) && #[trigger] opened.ensures((), two) ==> one == two,
    ensures last_relay_rule(dispatch, restarted, opened, result),
))]
pub fn last_relay<D, R, F: FnOnce(D) -> R, G: FnOnce() -> R>(
    dispatch: Option<D>,
    restarted: F,
    opened: G,
) -> R {
    match dispatch {
        Some(dispatch) => restarted(dispatch),
        None => opened(),
    }
}

// Rule — A stored field counts only when it is there and is not null.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nullable_field_rule(stored, null, result)))]
pub fn nullable_field<V>(stored: Option<V>, null: bool) -> Option<V> {
    if null {
        None
    } else {
        stored
    }
}
