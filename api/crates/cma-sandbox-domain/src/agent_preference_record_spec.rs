use crate::profiles::agent::retained_optional_text;

verus! {

pub open spec fn retained_agent_preferences_rule(
    left: &AgentPreferences, right: &AgentPreferences, equal: bool,
) -> bool {
    equal == ((retained_optional_text(&left.title), left.revision)
        == (retained_optional_text(&right.title), right.revision))
}


pub open spec fn valid_title_rule(title: Seq<char>, valid: bool) -> bool {
    let allowed = {
        &&& 1 <= title.len() <= 64
        &&& !title[0].is_whitespace()
        &&& !title.last().is_whitespace()
        &&& forall |i: int| 0 <= i < title.len() ==> {
            let scalar = (#[trigger] title[i]) as u32;
            32 <= scalar && !(127 <= scalar < 160)
        }
    };
    valid == allowed
}

pub open spec fn empty_preferences_rule(preferences: &AgentPreferences, empty: bool) -> bool {
    empty <==> preferences.title is None && preferences.revision == 0
}

pub open spec fn preferences_validation_rule(preferences: &AgentPreferences, result: Result<(), SandboxModelError>) -> bool {
    let kept = preferences.title is None || valid_title_rule(preferences.title->0@, true);
    match result {
        Ok(()) => kept,
        Err(SandboxModelError::InvalidValue { field }) => !kept && field@ == "agent.preferences.title"@,
        _ => false,
    }
}

} // verus!
