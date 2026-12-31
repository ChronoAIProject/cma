verus! {

pub open spec fn adoption_request_rule(enabled: bool, interrupts: bool, asked: bool) -> bool {
    asked <==> enabled && !interrupts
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

pub open spec fn adoption_checkpoint_rule(checkpoint: Option<CarriedCheckpoint>, fits: bool) -> bool {
    fits <==> (checkpoint matches Some(checkpoint) ==> checkpoint.same_agent && checkpoint.same_entries)
}

}
