verus! {

pub open spec fn first_binding_onboarding_rule(proof: OnboardingProof<'_>, proved: bool) -> bool {
    proved <==> {
        &&& proof.is_onboarding
        &&& proof.created_at.0@ == proof.created_at.1@
        &&& proof.fingerprint.0@ == proof.fingerprint.1@
        &&& proof.same_origin
        &&& proof.same_owner
        &&& proof.same_creator
    }
}

} // verus!
