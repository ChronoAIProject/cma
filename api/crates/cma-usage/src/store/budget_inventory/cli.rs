use super::{observe, CompleteInventory, Limits, ObservationPorts, Result};
use crate::{
    completeness_delivery::first_difference,
    inventory_driver_rules::{
        inventory_command_selected, inventory_destination_argument, inventory_destination_plan,
        inventory_reopened_file, InventoryDestination, InventoryFileIdentity,
        InventoryPublishedFile, INVENTORY_COMMAND_FLAG,
    },
};
use mongodb::{options::ClientOptions, Client};
use std::{fs, io::Read, os::unix::fs::MetadataExt, path::Path, time::Duration};

const OUTPUT: &str = "turn_inventory_private_new_file_required";

#[derive(Clone, Copy)]
pub struct FilePorts {
    pub require_parent: fn(&Path) -> Result<()>,
    pub publish: fn(&Path, &[u8]) -> Result<()>,
}

pub struct ConnectionConfiguration {
    pub uri: String,
    pub database: String,
}

// formal: core — Decide CLI dispatch using the proved scan of the original argument strings. | inventory_driver_rules::inventory_command_selected
pub fn is_command(arguments: &[String]) -> bool {
    let arguments: Vec<_> = arguments.iter().map(|argument| argument.as_bytes()).collect();
    inventory_command_selected(&arguments, INVENTORY_COMMAND_FLAG.as_bytes())
}

// formal: core — Resolve the proved literal flag and single argument before the filesystem or configuration can be read. | inventory_driver_rules::inventory_destination_argument
fn destination(arguments: &[String], files: FilePorts) -> Result<&Path> {
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let output = inventory_destination_argument(&arguments).ok_or("turn_inventory_usage")?;
    let path = Path::new(output);
    require_destination(path, files)?;
    Ok(path)
}

// formal: core — Check the proved CLI argument rule before reading configuration or opening a MongoDB client. | inventory_driver_rules::inventory_destination_argument
pub async fn command(
    arguments: &[String],
    configuration: fn() -> Result<ConnectionConfiguration>,
    files: FilePorts,
    observation: ObservationPorts<'_>,
) -> Result<String> {
    let path = destination(arguments, files)?;
    tokio::time::timeout(Duration::from_secs(75), async {
        let configuration = configuration()?;
        let mut options = ClientOptions::parse(configuration.uri)
            .await
            .map_err(|_| "turn_inventory_connection_failed")?;
        options.server_selection_timeout = Some(Duration::from_secs(5));
        options.connect_timeout = Some(Duration::from_secs(5));
        options.retry_reads = Some(false);
        options.retry_writes = Some(false);
        options.app_name = Some("cma-turn-budget-inventory".into());
        let client =
            Client::with_options(options).map_err(|_| "turn_inventory_connection_failed")?;
        let report = observe(
            &client,
            &client.database(&configuration.database),
            Limits::default(),
            observation,
        )
        .await?;
        publish(path, &report, files)
    })
    .await
    .map_err(|_| "turn_inventory_timeout")?
}

// formal: core — Check canonical filesystem custody before probing the target, then require an actual NotFound from the proved destination plan. | inventory_driver_rules::inventory_destination_plan
fn require_destination(path: &Path, files: FilePorts) -> Result<()> {
    (files.require_parent)(path).map_err(|_| OUTPUT)?;
    let parent = path.parent().ok_or(OUTPUT)?;
    let canonical = fs::canonicalize(parent).ok().as_deref() == Some(parent);
    if !matches!(
        inventory_destination_plan(canonical, None),
        InventoryDestination::CheckTarget
    ) {
        return Err(OUTPUT);
    }
    let absent = matches!(fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    if !matches!(
        inventory_destination_plan(canonical, Some(absent)),
        InventoryDestination::Create
    ) {
        return Err(OUTPUT);
    }
    Ok(())
}

// formal: core — Apply the proved reopened-file identity check to actual filesystem metadata and compare all retained bytes before reporting success. | inventory_driver_rules::inventory_reopened_file
pub fn publish(path: &Path, report: &CompleteInventory, files: FilePorts) -> Result<String> {
    require_destination(path, files)?;
    (files.publish)(path, report.bytes()).map_err(|_| OUTPUT)?;
    let before = fs::symlink_metadata(path).map_err(|_| OUTPUT)?;
    let file = fs::File::open(path).map_err(|_| OUTPUT)?;
    let opened = file.metadata().map_err(|_| OUTPUT)?;
    let before = InventoryPublishedFile {
        regular: before.is_file(),
        mode: before.mode(),
        links: before.nlink(),
        identity: InventoryFileIdentity {
            device: before.dev(),
            inode: before.ino(),
        },
    };
    let opened = InventoryFileIdentity {
        device: opened.dev(),
        inode: opened.ino(),
    };
    if !inventory_reopened_file(&before, &opened) {
        return Err(OUTPUT);
    }
    let mut bytes = Vec::new();
    file.take(Limits::default().output_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| OUTPUT)?;
    if first_difference(&bytes, report.bytes()).is_some() {
        return Err(OUTPUT);
    }
    Ok(report.receipt())
}
