use super::SharedOwned;

cma_sandbox_adapter::erase_shared_ingress_source!(
    SharedOwned,
    crate::hosted::HostedSubscriptionSource,
    crate::hosted::HostedBackend,
    crate::hosted::HostedAccessToolSource,
    crate::hosted::HostedProviderToolSource,
);
