//! Persistent Home admission and initial binding authority.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_binding_spec.rs");

/// The next observation from the filesystem or its decoded installation record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeBindingObservation<B> {
    Configuration { bound: bool },
    Binding(Option<B>),
    Installation { present: bool },
    Directory { uninitialized: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeBindingStep<B> {
    Unbound,
    ReadBinding,
    Reuse(B),
    InspectInstallation,
    InspectDirectory,
    Create,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures home_binding_step_rule(observation, result),
))]
pub fn plan_home_binding<B>(observation: HomeBindingObservation<B>) -> HomeBindingStep<B> {
    match observation {
        HomeBindingObservation::Configuration { bound: false } => HomeBindingStep::Unbound,
        HomeBindingObservation::Configuration { bound: true } => HomeBindingStep::ReadBinding,
        HomeBindingObservation::Binding(Some(binding)) => HomeBindingStep::Reuse(binding),
        HomeBindingObservation::Binding(None) => HomeBindingStep::InspectInstallation,
        HomeBindingObservation::Installation { present: false } => {
            HomeBindingStep::InspectDirectory
        }
        HomeBindingObservation::Directory {
            uninitialized: true,
        } => HomeBindingStep::Create,
        HomeBindingObservation::Installation { present: true }
        | HomeBindingObservation::Directory {
            uninitialized: false,
        } => HomeBindingStep::Refuse,
    }
}

/// Version, Sandbox ID, persistent Home identity and generation.
pub type HomeBindingIdentity<'a> = (u8, &'a str, &'a str, u64);

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures initial_binding_matches_rule(observed, expected, result),
))]
pub fn initial_binding_matches(
    observed: Option<(HomeBindingIdentity<'_>, bool)>,
    expected: HomeBindingIdentity<'_>,
) -> bool {
    let Some(((version, sandbox, home, generation), false)) = observed else {
        return false;
    };
    version == expected.0 && sandbox == expected.1 && home == expected.2 && generation == expected.3
}
