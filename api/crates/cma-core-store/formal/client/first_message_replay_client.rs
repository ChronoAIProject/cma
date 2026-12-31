use cma_core_store::trigger_first_messages::replay::rules::*;
use vstd::prelude::*;

verus! {

fn another_creation_proves_no_onboarding() {
    proof { reveal_strlit("then"); reveal_strlit("later"); reveal_strlit("request"); reveal_strlit("other"); }
    let own = OnboardingProof { is_onboarding: true, created_at: ("then", "then"), fingerprint: ("request", "request"), same_origin: true, same_owner: true, same_creator: true };
    let proved = onboarding_is_proved(own);
    let recreated = onboarding_is_proved(OnboardingProof { created_at: ("then", "later"), ..own });
    let changed = onboarding_is_proved(OnboardingProof { fingerprint: ("request", "other"), ..own });
    let stranger = onboarding_is_proved(OnboardingProof { same_creator: false, ..own });
    let sold = onboarding_is_proved(OnboardingProof { same_owner: false, ..own });
    let moved = onboarding_is_proved(OnboardingProof { same_origin: false, ..own });
    let launched = onboarding_is_proved(OnboardingProof { is_onboarding: false, ..own });
    assert(proved && !recreated && !changed && !stranger && !sold && !moved && !launched); // checks first_binding_onboarding_rule with first_message_replay_client::another_creation_proves_no_onboarding in trigger_first_messages::an_onboarding_is_proved_by_the_creation_of_its_agent
}

} // verus!
