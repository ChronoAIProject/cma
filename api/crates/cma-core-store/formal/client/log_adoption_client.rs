use cma_core_store::agent_log_segments::conversation::adoption::rules::*;
use cma_core_store::compared::rules::{one_answer, Compared};
use cma_conversation_types::sandbox::agent_operation::AgentOperationKind;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn operation(log: &u8) -> (operation: Option<AgentOperationKind>)
    ensures operation == (if *log == 0 { None } else if *log == 1 { Some(AgentOperationKind::SendMessage) } else { Some(AgentOperationKind::Interrupt) }),
{
    if *log == 0 {
        None
    } else if *log == 1 {
        Some(AgentOperationKind::SendMessage)
    } else {
        Some(AgentOperationKind::Interrupt)
    }
}

pub fn a_stop_never_waits_for_an_adoption(message: &[u8], stop: &[u8])
    requires message@ == seq![0u8, 1u8], stop@ == seq![0u8, 1u8, 2u8],
{
    let asked = adoption_asked(true, message, operation);
    let stopped = adoption_asked(true, stop, operation);
    let closed = adoption_asked(false, message, operation);
    let ghost last = stop@[2];
    assert(asked && !stopped && !closed && last == 2u8); // checks adoption_request_rule as log-adoption-request with log_adoption_client::a_stop_never_waits_for_an_adoption in agent_log_adoption::a_stop_never_waits_for_an_adoption
}

pub fn an_operator_names_an_agent_or_its_owner(agents: &[String], owners: &[String], none: &[String], agent: &str, owner: &str, other: &str)
    requires agents@.len() == 1, owners@.len() == 1, none@.len() == 0, agents@[0]@ == agent@, owners@[0]@ == owner@, other@ != agent@, other@ != owner@,
{
    let direct = names_agent(agents, none, agent, other);
    let owned = names_agent(none, owners, other, owner);
    let swapped = names_agent(agents, owners, other, other);
    let empty = names_agent(none, none, agent, owner);
    assert(direct && owned && !swapped && !empty); // checks adoption_name_rule as log-adoption-name with log_adoption_client::an_operator_names_an_agent_or_its_owner in agent_log_adoption::an_operator_names_an_agent_or_its_owner
}

pub fn a_log_is_adopted_only_for_a_reason() {
    let legacy = AdoptionFacts { gate: true, segmented: Some(false), selected: true, named: false, valid: Some(true), pressed: None, admitted: None };
    let closed = adoption_step(AdoptionFacts { gate: false, ..legacy });
    let unread = adoption_step(AdoptionFacts { segmented: None, ..legacy });
    let segmented = adoption_step(AdoptionFacts { segmented: Some(true), ..legacy });
    let unchecked = adoption_step(AdoptionFacts { valid: None, ..legacy });
    let refused = adoption_step(AdoptionFacts { valid: Some(false), ..legacy });
    let foreign = adoption_step(AdoptionFacts { valid: Some(false), selected: false, ..legacy });
    let measured = adoption_step(legacy);
    let named = adoption_step(AdoptionFacts { named: true, ..legacy });
    let pressed = adoption_step(AdoptionFacts { pressed: Some(true), ..legacy });
    let early = adoption_step(AdoptionFacts { pressed: Some(false), ..legacy });
    let admitted = adoption_step(AdoptionFacts { selected: false, admitted: Some(true), ..legacy });
    let unasked = adoption_step(AdoptionFacts { pressed: Some(false), admitted: Some(false), ..legacy });
    assert(closed is Keep && unread is ReadAgent && segmented is Keep && unchecked is Validate && refused is Refuse && foreign is Keep && measured is Measure && named is Adopt && pressed is Adopt && early is ReadAdmission && admitted is Adopt && unasked is Keep); // checks adoption_step_rule as log-adoption-step with log_adoption_client::a_log_is_adopted_only_for_a_reason in agent_log_adoption::a_log_is_adopted_only_for_a_reason
}

pub fn a_carried_checkpoint_describes_the_publication() {
    let exact = checkpoint_fits(Some(CarriedCheckpoint { agent: Compared { actual: &1u8, expected: &1u8, equal: same }, entries: Compared { actual: &2u8, expected: &2u8, equal: same } }));
    let agent = checkpoint_fits(Some(CarriedCheckpoint { agent: Compared { actual: &9u8, expected: &1u8, equal: same }, entries: Compared { actual: &2u8, expected: &2u8, equal: same } }));
    let entries = checkpoint_fits(Some(CarriedCheckpoint { agent: Compared { actual: &1u8, expected: &1u8, equal: same }, entries: Compared { actual: &9u8, expected: &2u8, equal: same } }));
    let mut free = Some(CarriedCheckpoint { agent: Compared { actual: &9u8, expected: &1u8, equal: same }, entries: Compared { actual: &2u8, expected: &2u8, equal: same } });
    free = None;
    let none = checkpoint_fits(free);
    assert(none && exact && !agent && !entries); // checks adoption_checkpoint_rule as log-adoption-checkpoint with log_adoption_client::a_carried_checkpoint_describes_the_publication in agent_log_adoption::a_carried_checkpoint_describes_the_publication
}

/// The same carried checkpoint has one answer.
proof fn a_carried_checkpoint_has_one_answer<'a, C, A, E: Fn(&'a C, &'a A) -> bool, L, F: Fn(&'a L, &'a L) -> bool>(
    checkpoint: Option<CarriedCheckpoint<'a, C, A, E, L, F>>, one: bool, other: bool,
)
    requires
        checkpoint matches Some(carried) ==> one_answer(carried.agent) && one_answer(carried.entries),
        adoption_checkpoint_rule(checkpoint, one),
        adoption_checkpoint_rule(checkpoint, other),
    ensures
        one == other,
{
}

}
