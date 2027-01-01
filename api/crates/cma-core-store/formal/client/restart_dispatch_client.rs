use cma_core_store::agent_restart_dispatch::rules::*;
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, OpExecPhase};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn an_effect_ran_on_the_stopped_runtime(id: &str, other: &str)
    requires id@ != other@,
{
    let origin = EffectOrigin { fence: 3, sandbox: id, generation: 2, home: id, boot: id, workspace: Some(id) };
    let stop = StoppedRuntime { fence: 9, sandbox: id, generation: 2, home: id, boot: id, conversation: id };
    let exact = origin_matches(&origin, &stop, id);
    let unset = origin_matches(&EffectOrigin { fence: 0, ..origin }, &stop, id);
    let rebooted = origin_matches(&EffectOrigin { boot: other, ..origin }, &stop, id);
    let later = origin_matches(&EffectOrigin { generation: 3, ..origin }, &stop, id);
    let unscoped = origin_matches(&EffectOrigin { workspace: None, ..origin }, &stop, id);
    assert(exact && !unset && !rebooted && !later && !unscoped); // checks origin_rule with restart_dispatch_client::an_effect_ran_on_the_stopped_runtime in restart_dispatch::a_settled_restart_ran_on_the_stopped_runtime
}

fn a_restart_reopens_one_conversation(id: &str, key: &str, other: &str)
    requires id@ != other@, key@ != other@,
{
    let origin = EffectOrigin { fence: 3, sandbox: id, generation: 2, home: id, boot: id, workspace: Some(id) };
    let effect = RestartEffect { operation: id, write_fence: 4, origin, key, slot: id, conversation: id, payload: id, attachment_key: key, attachment_slot: id, attachment_request: id, resume: Some(id), stream: None };
    let exact = reopen_matches(&effect, key, id, id, Some(id), || -> (r: bool) ensures r { true });
    let broken = reopen_matches(&effect, key, id, id, Some(id), || -> (r: bool) ensures !r { false });
    let sibling = reopen_matches(&RestartEffect { attachment_slot: other, ..effect }, key, id, id, Some(id), || -> (r: bool) ensures r { true });
    let fresh = reopen_matches(&RestartEffect { resume: None, ..effect }, key, id, id, Some(id), || -> (r: bool) ensures r { true });
    let changed = reopen_matches(&effect, key, id, id, Some(other), || -> (r: bool) ensures r { true });
    assert(exact && !broken && !sibling && !fresh && !changed); // checks reopen_rule with restart_dispatch_client::a_restart_reopens_one_conversation in restart_dispatch::relay_successor_refuses_a_different_slot_or_stop_identity
}

fn a_pinned_restart_has_its_running_operation(id: &str, key: &str) {
    let origin = EffectOrigin { fence: 3, sandbox: id, generation: 2, home: id, boot: id, workspace: Some(id) };
    let effect = RestartEffect { operation: id, write_fence: 4, origin, key, slot: id, conversation: id, payload: id, attachment_key: key, attachment_slot: id, attachment_request: id, resume: Some(id), stream: None };
    let lease = LeaseObservation { id, kind: MajorOpKind::RestartAgent, fence: 5, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 3 };
    let agent = EffectAgent { id, workspace: id, sandbox: id, created: id, conversation: Some(id) };
    let exact = dispatch_matches(&effect, &lease, &agent, key, Some(id), || -> (r: bool) ensures r { true });
    let later = dispatch_matches(&RestartEffect { write_fence: 6, ..effect }, &lease, &agent, key, Some(id), || -> (r: bool) ensures r { true });
    let earlier = dispatch_matches(&RestartEffect { write_fence: 2, ..effect }, &lease, &agent, key, Some(id), || -> (r: bool) ensures r { true });
    let empty = dispatch_matches(&RestartEffect { stream: Some(0), ..effect }, &lease, &agent, key, Some(id), || -> (r: bool) ensures r { true });
    let unnamed = dispatch_matches(&effect, &lease, &EffectAgent { conversation: None, ..agent }, key, Some(id), || -> (r: bool) ensures r { true });
    assert(exact && !later && !earlier && !empty && !unnamed); // checks dispatch_rule with restart_dispatch_client::a_pinned_restart_has_its_running_operation in restart_dispatch::a_pinned_restart_stays_inside_its_operation
}

fn a_settled_restart_opened_the_last_relay(id: &str, key: &str, request: &str)
    requires id@.len() > 0,
{
    let origin = EffectOrigin { fence: 3, sandbox: id, generation: 2, home: id, boot: id, workspace: Some(id) };
    let effect = RestartEffect { operation: id, write_fence: 4, origin, key, slot: id, conversation: id, payload: id, attachment_key: key, attachment_slot: id, attachment_request: request, resume: Some(id), stream: None };
    let stop = StoppedRuntime { fence: 9, sandbox: id, generation: 2, home: id, boot: id, conversation: id };
    let agent = EffectAgent { id, workspace: id, sandbox: id, created: id, conversation: Some(id) };
    let relay = settled_restart(&effect, &origin, &stop, &agent, key, Some(id), || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let unproved = settled_restart(&effect, &origin, &stop, &agent, key, Some(id), || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let after = settled_restart(&effect, &origin, &StoppedRuntime { fence: 4, ..stop }, &agent, key, Some(id), || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let moved = settled_restart(&effect, &EffectOrigin { fence: 2, ..origin }, &stop, &agent, key, Some(id), || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(relay is Some && relay->0.key@ == key@ && relay->0.request@ == request@ && unproved is None && after is None && moved is None); // checks settled_restart_rule with restart_dispatch_client::a_settled_restart_opened_the_last_relay in restart_dispatch::a_settled_restart_ran_on_the_stopped_runtime
}

fn the_first_open_agrees_with_its_witness(id: &str, key: &str, request: &str, other: &str)
    requires id@.len() > 0, id@ != other@, cma_core_store::rules::lower_hex_rule(request.spec_bytes(), true),
{
    let origin = EffectOrigin { fence: 3, sandbox: id, generation: 2, home: id, boot: id, workspace: Some(id) };
    let place = OpenPlace { path: id, branch: id, base: id };
    let proof = OpenProof { agent: id, key, request, authority: 4, conversation: id, place };
    let witness = OpenWitness { operation: id, fence: Some(3), created: Some(id), request: Some(request), origin, proof };
    let stop = StoppedRuntime { fence: 9, sandbox: id, generation: 2, home: id, boot: id, conversation: id };
    let agent = EffectAgent { id, workspace: id, sandbox: id, created: id, conversation: None };
    let relay = first_open(&witness, &stop, &agent, &place, key);
    let elsewhere = first_open(&witness, &stop, &agent, &OpenPlace { branch: other, ..place }, key);
    let lower = first_open(&OpenWitness { proof: OpenProof { authority: 2, ..proof }, ..witness }, &stop, &agent, &place, key);
    let after = first_open(&OpenWitness { proof: OpenProof { authority: 9, ..proof }, ..witness }, &stop, &agent, &place, key);
    let undated = first_open(&OpenWitness { created: None, ..witness }, &stop, &agent, &place, key);
    assert(relay is Some && relay->0.key@ == key@ && relay->0.request@ == request@ && elsewhere is None && lower is None && after is None && undated is None); // checks first_open_rule with restart_dispatch_client::the_first_open_agrees_with_its_witness in restart_dispatch::a_first_open_agrees_with_its_witness
}

fn a_settled_restart_answers_first() {
    let restarted = last_relay(Some(7u64), |dispatch: u64| -> (r: u64) ensures r == dispatch { dispatch }, || -> (r: u64) ensures r == 1 { 1 });
    let opened = last_relay(None, |dispatch: u64| -> (r: u64) ensures r == dispatch { dispatch }, || -> (r: u64) ensures r == 1 { 1 });
    assert(restarted == 7 && opened == 1); // checks last_relay_rule with restart_dispatch_client::a_settled_restart_answers_first in restart_dispatch::relay_predecessor_prefers_the_last_completed_restart_and_requires_its_boot
}

fn a_null_field_is_absent() {
    let kept = nullable_field(Some(7u64), false);
    let null = nullable_field(Some(7u64), true);
    let missing = nullable_field::<u64>(None, false);
    assert(kept == Some(7u64) && null is None && missing is None); // checks nullable_field_rule with restart_dispatch_client::a_null_field_is_absent in restart_dispatch::an_unreadable_field_names_itself
}

/// The same inputs have one answer.
proof fn reopen_matches_has_one_answer<F: FnOnce() -> bool>(
    effect: &RestartEffect<'_>, key: &str, agent: &str, conversation: &str, digest: Option<&str>, sealed: F, one: bool, other: bool,
)
    requires
        sealed.requires(()),
        forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
        reopen_rule(effect, key, agent, conversation, digest, sealed, one),
        reopen_rule(effect, key, agent, conversation, digest, sealed, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn dispatch_matches_has_one_answer<F: FnOnce() -> bool>(
    effect: &RestartEffect<'_>, lease: &LeaseObservation<'_>, agent: &EffectAgent<'_>, key: &str, digest: Option<&str>, sealed: F, one: bool, other: bool,
)
    requires
        sealed.requires(()),
        forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
        dispatch_rule(effect, lease, agent, key, digest, sealed, one),
        dispatch_rule(effect, lease, agent, key, digest, sealed, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn settled_restart_has_one_answer<'a, F: FnOnce() -> bool, G: FnOnce() -> bool>(
    effect: &RestartEffect<'a>, finality: &EffectOrigin<'_>, stop: &StoppedRuntime<'_>, agent: &EffectAgent<'_>, key: &str, digest: Option<&str>, sealed: F, proved: G, one: Option<RelayEffect<'a>>, other: Option<RelayEffect<'a>>,
)
    requires
        sealed.requires(()), proved.requires(()),
        forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] proved.ensures((), yes) && proved.ensures((), !yes)),
        settled_restart_rule(effect, finality, stop, agent, key, digest, sealed, proved, one),
        settled_restart_rule(effect, finality, stop, agent, key, digest, sealed, proved, other),
    ensures
        (one is Some) == (other is Some) && (one matches Some(left) ==> other matches Some(right) ==> left.key@ == right.key@ && left.request@ == right.request@),
{
}

/// The same inputs have one answer.
proof fn last_relay_has_one_answer<D, R, F: FnOnce(D) -> R, G: FnOnce() -> R>(
    dispatch: Option<D>, restarted: F, opened: G, one: R, other: R,
)
    requires
        dispatch is Some ==> restarted.requires((dispatch->0,)), opened.requires(()),
        dispatch matches Some(sent) ==> forall |one: R, two: R| restarted.ensures((sent,), one) && restarted.ensures((sent,), two) ==> one == two,
        forall |one: R, two: R| opened.ensures((), one) && opened.ensures((), two) ==> one == two,
        last_relay_rule(dispatch, restarted, opened, one),
        last_relay_rule(dispatch, restarted, opened, other),
    ensures
        one == other,
{
}

}
