use cma_core_store::agent_log_segments::conversation::adoption::rules::*;
use vstd::prelude::*;

verus! {

pub fn a_stop_never_waits_for_an_adoption() {
    let asked = adoption_asked(true, false);
    let stop = adoption_asked(true, true);
    let closed = adoption_asked(false, false);
    assert(asked && !stop && !closed); // checks adoption_request_rule as log-adoption-request with log_adoption_client::a_stop_never_waits_for_an_adoption in agent_log_adoption::a_stop_never_waits_for_an_adoption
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
    let none = checkpoint_fits(None);
    let same = checkpoint_fits(Some(CarriedCheckpoint { same_agent: true, same_entries: true }));
    let agent = checkpoint_fits(Some(CarriedCheckpoint { same_agent: false, same_entries: true }));
    let entries = checkpoint_fits(Some(CarriedCheckpoint { same_agent: true, same_entries: false }));
    assert(none && same && !agent && !entries); // checks adoption_checkpoint_rule as log-adoption-checkpoint with log_adoption_client::a_carried_checkpoint_describes_the_publication in agent_log_adoption::a_carried_checkpoint_describes_the_publication
}

}
