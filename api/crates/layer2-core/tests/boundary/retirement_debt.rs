use layer2_core::sandbox::retirement_debt_rules::{
    effect_is_retirement_local, every_effect_is_retirement_local,
};
use layer2_core::sandbox::AgentEffect::{self, *};

const LOCAL: [AgentEffect; 3] = [AddWorktree, MaterializeHome, OpenConversation];
const OUTSIDE: [AgentEffect; 3] = [CloseProcess, RemoveHome, RemoveWorktree];

#[test]
fn a_retirement_ends_only_the_effects_of_its_own_home_and_runtime() {
    assert!(LOCAL.into_iter().all(effect_is_retirement_local));
    assert!(!OUTSIDE.into_iter().any(effect_is_retirement_local));
}

#[test]
fn one_outside_effect_holds_a_retirement_at_every_place() {
    assert!(every_effect_is_retirement_local(&[]));
    assert!(every_effect_is_retirement_local(&LOCAL));
    for outside in OUTSIDE {
        assert!(!every_effect_is_retirement_local(&[outside]));
        for place in 0..LOCAL.len() {
            let mut effects = LOCAL;
            effects[place] = outside;
            assert!(
                !every_effect_is_retirement_local(&effects),
                "{place} {outside:?}"
            );
        }
    }
}
