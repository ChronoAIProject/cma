use cma_operation_runner::fenced_timeout::provision_provider_failure::*;
use vstd::prelude::*;

verus! {

pub fn check_provision_provider_failure() {
    let stale = provision_provider_failure(CreateProviderError::StaleFence, 3);
    let tied = provision_provider_failure(CreateProviderError::RuntimeStartupHold(3), 3);
    let before = provision_provider_failure(CreateProviderError::RuntimeStartupHold(2), 3);
    let retry = provision_provider_failure(CreateProviderError::NativePoolDefinitionAbsent, 3);
    let terminal = provision_provider_failure(CreateProviderError::AtCapacity, 3);
    assert(stale is CustodyLost && tied is Fatal && before is LogRetry && retry is LogRetry && terminal is LogFatal); // checks provision_provider_failure_result with provision_provider_failure_client::check_provision_provider_failure in fenced_timeout::provision_provider_failure::create_provider_failure_preserves_startup_ties_and_refusals
}

}
