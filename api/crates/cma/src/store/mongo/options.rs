//! Preserve configured driver defaults and attach startup command observations.
use layer2_core::StoreError;
use mongodb::options::ClientOptions;

pub(super) async fn connection_options(
    uri: &str,
    database: &str,
) -> Result<ClientOptions, StoreError> {
    let mut options = ClientOptions::parse(uri)
        .await
        .map_err(|error| StoreError::Unavailable(format!("connect to MongoDB: {error}")))?;
    if options.max_pool_size.is_none() {
        options.max_pool_size = Some(64);
    }
    if options.min_pool_size.is_none() {
        options.min_pool_size = Some(options.max_pool_size.unwrap_or(64).min(24));
    }
    super::super::transaction_barrier::bind(&mut options, database);
    // Preserve explicit URI pool options; raise the unspecified application
    // pool default from the driver's 10 to 64 for concurrent traffic.
    super::super::mongo_latency::observe(&mut options);
    crate::startup::Dependency::attach(&mut options);
    #[cfg(test)]
    if let Ok(handler) = STARTUP_COMMANDS.try_with(Clone::clone) {
        options.command_event_handler = Some(handler);
    }
    Ok(options)
}

#[cfg(test)]
tokio::task_local! {
    pub(in crate::store) static STARTUP_COMMANDS: mongodb::event::EventHandler<mongodb::event::command::CommandEvent>;
}
