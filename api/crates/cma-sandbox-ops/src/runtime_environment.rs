//! Preserve the original deployment, profile, service and environment inputs.

use crate::runtime_key_order::ordered_latest_values;
use crate::runtime_mapping_rules::{own_credentials, ModelAccess};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_environment_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EnvironmentFields<'a, R> {
    pub sandbox: &'a str,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub image: Option<&'a str>,
    pub entries: Vec<(&'a str, &'a str)>,
    pub reaches: R,
    pub own_credential: bool,
    pub created_by: Option<&'a str>,
}

// Rule — Preserve the profile and service inputs, use the last value for each environment name, and select credential mode from the profile alone.
#[cfg_attr(verus_keep_ghost, verus_spec(output =>
    ensures environment_fields_rule(sandbox, cpu_millis, memory_mib, image, entries, reaches, access, deployment, output),
))]
#[allow(clippy::too_many_arguments)]
pub fn environment_fields<'a, R>(
    sandbox: &'a str,
    cpu_millis: u32,
    memory_mib: u32,
    image: Option<&'a str>,
    entries: Vec<(&'a str, (usize, &'a str))>,
    reaches: R,
    access: ModelAccess,
    deployment: &'a str,
) -> EnvironmentFields<'a, R> {
    EnvironmentFields {
        sandbox,
        cpu_millis,
        memory_mib,
        image,
        entries: ordered_latest_values(entries),
        reaches,
        own_credential: own_credentials(access),
        created_by: Some(deployment),
    }
}
