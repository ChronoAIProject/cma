//! Apply pool limits while preserving every other driver option.
use mongodb::options::ClientOptions;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("client_options_spec.rs");

// formal: core — Read the driver pool limits and apply the checked defaults. | client_options::application_pool_limits
pub fn configure_application_pool(options: &mut ClientOptions) {
    let (maximum, minimum) = application_pool_limits(options.max_pool_size, options.min_pool_size);
    options.max_pool_size = Some(maximum);
    options.min_pool_size = Some(minimum);
}

/// Rule — Keep explicit sizes, default the maximum to 64 and default the minimum to at most 24.
#[cfg_attr(verus_keep_ghost, verus_spec(limits => ensures application_pool_rule(maximum, minimum, limits)))]
pub fn application_pool_limits(maximum: Option<u32>, minimum: Option<u32>) -> (u32, u32) {
    let maximum = maximum.unwrap_or(64);
    let minimum = match minimum {
        Some(value) => value,
        None if maximum < 24 => maximum,
        None => 24,
    };
    (maximum, minimum)
}

// formal: core — Apply the exact readiness database and pool sizes. | MongoDB options | Copy the checked database and sizes into the driver options. | client_options::readiness_pool_settings
pub fn configure_readiness_pool(options: &mut ClientOptions, database: &str) {
    let settings = readiness_pool_settings(database);
    options.default_database = Some(settings.database.to_owned());
    options.max_pool_size = Some(settings.maximum);
    options.min_pool_size = Some(settings.minimum);
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReadinessPoolSettings<'a> {
    pub database: &'a str,
    pub maximum: u32,
    pub minimum: u32,
}

/// Rule — Use the caller's database, with one maximum connection and zero minimum.
#[cfg_attr(verus_keep_ghost, verus_spec(settings => ensures readiness_pool_rule(database, settings)))]
pub fn readiness_pool_settings(database: &str) -> ReadinessPoolSettings<'_> {
    ReadinessPoolSettings {
        database,
        maximum: 1,
        minimum: 0,
    }
}
