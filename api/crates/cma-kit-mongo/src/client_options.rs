//! Driver options for separate application and readiness pools.

use mongodb::{bson::doc, error::Result, options::ClientOptions, Database};

mod pool_limits;
pub use pool_limits::application_pool_limits;

/// Use the caller's fallback limits for URI fields that were omitted.
// formal: blocked — Parse the driver URI and apply the proved pool defaults. | mongodb | Driver URI parsing is asynchronous and the pool bounds are checked in application_pool_limits. | client_options::application_defaults_preserve_explicit_limits_and_cap_the_default_minimum
pub async fn application(
    uri: &str,
    default_maximum: u32,
    target_minimum: u32,
) -> Result<ClientOptions> {
    let mut options = ClientOptions::parse(uri).await?;
    let (maximum, minimum) = application_pool_limits(
        options.max_pool_size,
        options.min_pool_size,
        default_maximum,
        target_minimum,
    );
    options.max_pool_size = Some(maximum);
    options.min_pool_size = Some(minimum);
    Ok(options)
}

/// Configure an independent one-connection pool while preserving URI transport and authentication.
// formal: blocked — Keep the parsed URI options except for the configured database and dedicated pool limits. | mongodb | ClientOptions::parse resolves the URI through the driver. | client_options::dedicated_readiness_pool_preserves_uri_transport
pub async fn readiness(uri: &str, database: &str) -> Result<ClientOptions> {
    let mut options = ClientOptions::parse(uri).await?;
    crate::session::bind(&mut options, database);
    options.max_pool_size = Some(1);
    options.min_pool_size = Some(0);
    Ok(options)
}

// formal: blocked — Return the result of a single MongoDB ping to the supplied database. | mongodb | The driver sends the command and interprets its result. | topology_query::readiness_ping_preserves_command_and_driver_refusal
pub async fn ping(database: &Database) -> Result<()> {
    database.run_command(doc! { "ping": 1 }).await.map(|_| ())
}
