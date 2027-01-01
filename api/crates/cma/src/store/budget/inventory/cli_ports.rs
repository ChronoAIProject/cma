use super::{observation_ports, Result};
use crate::store::ledger_census::files;
use cma_usage::budget_inventory::cli::{self, ConnectionConfiguration, FilePorts};

pub(crate) use cma_usage::budget_inventory::cli::is_command;

const FILES: FilePorts = FilePorts {
    require_parent: files::require_parent,
    publish: files::publish,
};

// formal: blocked — Use std::env after Usage applies inventory_destination_argument and inventory_destination_plan. | malformed_inventory_command_refuses_before_database_or_service_startup
fn configuration() -> Result<ConnectionConfiguration> {
    let uri =
        std::env::var("CHRONO_MONGODB_URI").map_err(|_| "turn_inventory_configuration_required")?;
    let database = std::env::var("CHRONO_MONGODB_DATABASE")
        .map_err(|_| "turn_inventory_configuration_required")?;
    Ok(ConnectionConfiguration { uri, database })
}

// formal: blocked — Supply the existing application ports to the async Usage command that runs inventory_destination_argument before any connection. | malformed_inventory_command_refuses_before_database_or_service_startup
pub(crate) async fn command(arguments: &[String]) -> Result<String> {
    cli::command(arguments, configuration, FILES, observation_ports(None)).await
}

#[cfg(test)]
pub(super) fn publish(
    path: &std::path::Path,
    report: &cma_usage::budget_inventory::CompleteInventory,
) -> Result<String> {
    cli::publish(path, report, FILES)
}
