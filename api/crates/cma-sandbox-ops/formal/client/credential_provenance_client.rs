use cma_sandbox_ops::credential_provenance::ordinary_credential_effect;
use vstd::prelude::*;

verus! {
pub fn check_ordinary_credential_effect_rule<T, E>(admission: Result<(), E>, effect: T) {
    let ghost original = admission;
    let ghost intended = effect;
    let outcome = ordinary_credential_effect(admission, effect);
    let permitted = ordinary_credential_effect(Ok::<(), u64>(()), 15_u64);
    let refused = ordinary_credential_effect(Err(22_u64), 31_u64);
    let ghost exact = match original {
        Ok(()) => outcome == Ok(intended),
        Err(reason) => outcome == Err(reason),
    };
    assert(exact && permitted == Ok(15_u64) && refused == Err(22_u64)); // checks ordinary_credential_effect_rule with credential_provenance_client::check_ordinary_credential_effect_rule in credential_provenance::ordinary_credential_effect_waits_for_provenance
}
}
