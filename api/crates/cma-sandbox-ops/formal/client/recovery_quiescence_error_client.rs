use cma_sandbox_ops::recovery_quiescence_error_rules::*;

verus! {
pub fn check_quiescence_provider_transient_rule(failure: QuiescenceProviderFailure) {
    let result = quiescence_provider_transient(failure);
    let capacity = quiescence_provider_transient(QuiescenceProviderFailure::RuntimeCapacity);
    let other = quiescence_provider_transient(QuiescenceProviderFailure::Other);
    assert((result <==> !(failure is Other)) && capacity && !other); // checks quiescence_provider_transient_rule with recovery_quiescence_error::check_quiescence_provider_transient_rule in recovery_quiescence_error::all_provider_errors_keep_the_original_quiescence_result
}
}
