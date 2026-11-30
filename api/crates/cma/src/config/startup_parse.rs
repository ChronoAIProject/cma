use cma_effective_config::Origin;

use super::{feature_switches, runtime, sandbox_billing::CredentialLookup, *};

impl StartupConfig {
    pub(crate) fn from_env() -> Result<Self, String> {
        effective::parse(Origin::Default).map(|(config, _)| config)
    }

    #[cfg(test)]
    pub(crate) fn from_lookup(
        lookup: impl FnMut(&str) -> input::LookupResult,
    ) -> Result<Self, String> {
        Self::parse(lookup, &|_, _| {}, None)
    }

    pub(super) fn parse(
        lookup: impl FnMut(&str) -> input::LookupResult,
        observe: &impl Fn(&str, Origin),
        billing_credential: Option<&mut CredentialLookup<'_>>,
    ) -> Result<Self, String> {
        let mut lookup = feature_switches::with_observation(lookup, observe)?;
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
