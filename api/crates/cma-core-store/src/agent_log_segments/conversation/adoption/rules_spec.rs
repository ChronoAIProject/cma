use crate::agent_log_segments::writer_gate::rules::cohort_membership_rule;
use crate::compared::rules::{agree, one_answer};
verus! {

/// The log entry names its operation once.
#[verifier::prophetic]
pub open spec fn one_operation<'a, T, D: Fn(&'a T) -> Option<AgentOperationKind>>(delivered: D, log: &'a T) -> bool {
    &&& delivered.requires((log,))
    &&& forall |one: Option<AgentOperationKind>, other: Option<AgentOperationKind>|
        #[trigger] delivered.ensures((log,), one) && #[trigger] delivered.ensures((log,), other) ==> one == other
}

/// The log entry delivers a Stop.
#[verifier::prophetic]
pub open spec fn delivers_stop<'a, T, D: Fn(&'a T) -> Option<AgentOperationKind>>(delivered: D, log: &'a T) -> bool {
    delivered.ensures((log,), Some(AgentOperationKind::Interrupt))
}

#[verifier::prophetic]
pub open spec fn adoption_request_rule<'a, T: 'a, D: Fn(&'a T) -> Option<AgentOperationKind>>(enabled: bool, logs: Seq<T>, delivered: D, asked: bool) -> bool {
    asked <==> enabled && forall |i: int| 0 <= i < logs.len() ==> !delivers_stop(delivered, #[trigger] &logs[i])
}

pub open spec fn adoption_name_rule(agents: Seq<String>, owners: Seq<String>, agent: &str, owner: &str, named: bool) -> bool {
    named <==> cohort_membership_rule(agents, agent@, true) || cohort_membership_rule(owners, owner@, true)
}

/// The gate has decided about a valid publication on a legacy log.
pub open spec fn adoption_candidate(facts: AdoptionFacts) -> bool {
    facts.gate && facts.segmented == Some(false) && facts.valid == Some(true)
}

/// Neither the gate nor the pressure of the log asks for the adoption now.
pub open spec fn adoption_unasked(facts: AdoptionFacts) -> bool {
    !facts.selected || !facts.named && facts.pressed == Some(false)
}

pub open spec fn adoption_step_rule(facts: AdoptionFacts, step: AdoptionStep) -> bool {
    &&& (step is Adopt <==> adoption_candidate(facts) && {
        ||| facts.selected && (facts.named || facts.pressed == Some(true))
        ||| adoption_unasked(facts) && facts.admitted == Some(true)
    })
    &&& (step is Refuse <==> facts.gate && facts.segmented == Some(false) && facts.valid == Some(false) && facts.selected)
    &&& (step is ReadAgent <==> facts.gate && facts.segmented is None)
    &&& (step is Validate <==> facts.gate && facts.segmented == Some(false) && facts.valid is None)
    &&& (step is Measure <==> adoption_candidate(facts) && facts.selected && !facts.named && facts.pressed is None)
    &&& (step is ReadAdmission <==> adoption_candidate(facts) && adoption_unasked(facts) && facts.admitted is None)
}

#[verifier::prophetic]
pub open spec fn adoption_checkpoint_rule<'a, C, A, E, L, F>(checkpoint: Option<CarriedCheckpoint<'a, C, A, E, L, F>>, fits: bool) -> bool
    where E: Fn(&'a C, &'a A) -> bool, F: Fn(&'a L, &'a L) -> bool
{
    fits <==> (checkpoint matches Some(carried) ==> agree(carried.agent) && agree(carried.entries))
}

}
