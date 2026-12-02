use cma_effective_config::Origin;

use super::{feature_switches, runtime, sandbox_billing::CredentialContext, *};

impl StartupConfig {
    pub(crate) fn from_env() -> Result<Self, String> {
        Self::parse(strict_env, feature_switches::env_names(), &|_, _| {}, None)
    }

    #[cfg(test)]
    pub(crate) fn from_lookup(
        lookup: impl FnMut(&str) -> input::LookupResult,
    ) -> Result<Self, String> {
        Self::from_lookup_with_names(lookup, [])
    }

    #[cfg(test)]
    pub(super) fn from_lookup_with_names(
        lookup: impl FnMut(&str) -> input::LookupResult,
        names: impl IntoIterator<Item = String>,
    ) -> Result<Self, String> {
        Self::parse(lookup, names, &|_, _| {}, None)
    }

    pub(super) fn parse(
        lookup: impl FnMut(&str) -> input::LookupResult,
        names: impl IntoIterator<Item = String>,
        observe: &impl Fn(&str, Origin),
        billing_credential: Option<&CredentialContext>,
    ) -> Result<Self, String> {
        let mut lookup = feature_switches::with_observation(lookup, names, observe)?;
        match runtime::RuntimeMode::from_lookup(&mut lookup)? {
            runtime::RuntimeMode::Execution(provider) => {
                Config::with_provider(lookup, provider, observe, billing_credential)
                    .map(|config| Self::Execution(Box::new(config)))
            }
            runtime::RuntimeMode::BackendFree => BackendFreeConfig::from_lookup(lookup)
                .map(|config| Self::BackendFree(Box::new(config))),
        }
    }
}
