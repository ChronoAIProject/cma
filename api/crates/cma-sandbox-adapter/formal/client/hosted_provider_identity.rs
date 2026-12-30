use cma_sandbox_adapter::{matching_provider_identity, ProviderIdentityEvidence};
use vstd::prelude::*;

verus! {

pub fn check_observation_identity(observed: ProviderIdentityEvidence, expected: ProviderIdentityEvidence) {
    let actual = matching_provider_identity(observed, expected);
    let retained = ProviderIdentityEvidence {
        sandbox: "sandbox", generation: 8, image: "image", fingerprint: "spec", contract: "v4",
    };
    let matched = matching_provider_identity(retained, retained);
    let sandbox = matching_provider_identity(ProviderIdentityEvidence { sandbox: "other", ..retained }, retained);
    let generation = matching_provider_identity(ProviderIdentityEvidence { generation: 7, ..retained }, retained);
    let image = matching_provider_identity(ProviderIdentityEvidence { image: "other", ..retained }, retained);
    let spec = matching_provider_identity(ProviderIdentityEvidence { fingerprint: "other", ..retained }, retained);
    let contract = matching_provider_identity(ProviderIdentityEvidence { contract: "v3", ..retained }, retained);
    let ghost exact = observed.sandbox@ == expected.sandbox@ && observed.generation == expected.generation
        && observed.image@ == expected.image@ && observed.fingerprint@ == expected.fingerprint@
        && observed.contract@ == expected.contract@;
    assert(actual == exact && matched && !sandbox && !generation && !image && !spec && !contract); // checks provider_observation_identity_rule with hosted_provider_identity::check_observation_identity in hosted::provider_backend::tests::exact_adoption_distinguishes_absence_identity_mismatch_and_non_running_state
}

}
