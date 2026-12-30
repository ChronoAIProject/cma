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
    let maximum = match maximum {
        Some(value) => value,
        None => 64,
    };
    let minimum = match minimum {
        Some(value) => value,
        None if maximum < 24 => maximum,
        None => 24,
    };
    (maximum, minimum)
}

// formal: blocked — Set the caller's database and fixed pool sizes on driver options. | migration_contract::driver_pool_preserves_explicit_sizes
pub fn configure_readiness_pool(options: &mut ClientOptions, database: &str) {
    options.default_database = Some(database.to_owned());
    options.max_pool_size = Some(1);
    options.min_pool_size = Some(0);
}
