use super::SharedOwned;
use crate::hosted::HostedSubscriptionSource;

// Unsizing preserves the original allocation and its custody without a wrapper.
impl<T: HostedSubscriptionSource + 'static> From<SharedOwned<T>>
    for SharedOwned<dyn HostedSubscriptionSource>
{
    // formal: no decision — Carry the same allocation and storage through trait-object unsizing.
    fn from(source: SharedOwned<T>) -> Self {
        Self {
            value: source.value,
            storage: source.storage,
        }
    }
}

mod backend {
    use super::SharedOwned;
    use crate::hosted::HostedBackend;

    impl<T: HostedBackend + 'static> From<SharedOwned<T>> for SharedOwned<dyn HostedBackend> {
        // formal: no decision — Carry the same allocation and storage through trait-object unsizing.
        fn from(source: SharedOwned<T>) -> Self {
            Self {
                value: source.value,
                storage: source.storage,
            }
        }
    }
}

mod access_tool {
    use super::SharedOwned;
    use crate::hosted::HostedAccessToolSource;

    impl<T: HostedAccessToolSource + 'static> From<SharedOwned<T>>
        for SharedOwned<dyn HostedAccessToolSource>
    {
        // formal: no decision — Carry the same allocation and storage through trait-object unsizing.
        fn from(source: SharedOwned<T>) -> Self {
            Self {
                value: source.value,
                storage: source.storage,
            }
        }
    }
}

mod provider_tool {
    use super::SharedOwned;
    use crate::hosted::HostedProviderToolSource;

    impl<T: HostedProviderToolSource + 'static> From<SharedOwned<T>>
        for SharedOwned<dyn HostedProviderToolSource>
    {
        // formal: no decision — Carry the same allocation and storage through trait-object unsizing.
        fn from(source: SharedOwned<T>) -> Self {
            Self {
                value: source.value,
                storage: source.storage,
            }
        }
    }
}
