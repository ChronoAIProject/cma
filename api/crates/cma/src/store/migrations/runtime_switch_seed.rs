//! Explicit initialization from agreed effective values exported by each replica.

use std::io::Read;

use cma_runtime_policy::{RegistryV1, SwitchValues};
use layer2_core::{runtime_switches::ChangeId, SubjectId};
use mongodb::{options::ClientOptions, Client};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Result, IO};
use crate::config::effective::operator;
use crate::store::runtime_switches::{MongoRuntimeSwitchStore, SeedPlan};

const MAX_BYTES: u64 = 1024 * 1024;

pub(super) async fn command(arguments: &[String]) -> Option<Result<Value>> {
    let values: Vec<_> = arguments.iter().map(String::as_str).collect();
    match values.as_slice() {
        ["--migration-runtime-switch-seed-plan", path] => Some(plan(path)),
        ["--migration-runtime-switch-seed-apply", path, checksum, epoch, operation, actor] => {
            Some(apply(path, checksum, epoch, operation, actor).await)
        }
        [flag, ..] if flag.starts_with("--migration-runtime-switch-seed-") => {
            Some(Err("unsupported runtime switch seed arguments"))
        }
        _ => None,
    }
}

fn from_file(path: &str) -> Result<(SeedPlan, String)> {
    let file = std::fs::File::open(path).map_err(|_| "replica snapshots are unavailable")?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "replica snapshots could not be read")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("replica snapshots exceed input limit");
    }
    let snapshots: Vec<SwitchValues> =
        serde_json::from_slice(&bytes).map_err(|_| "replica snapshots are invalid")?;
    let plan = SeedPlan::dry_run(&snapshots)
        .map_err(|_| "effective values must be complete and agree across replicas")?;
    let mut hash = Sha256::new();
    hash.update(RegistryV1::defaults_hash());
    hash.update(serde_json::to_vec(plan.values()).map_err(|_| "seed plan encoding failed")?);
    Ok((plan, format!("{:x}", hash.finalize())))
}

fn plan(path: &str) -> Result<Value> {
    let (plan, checksum) = from_file(path)?;
    Ok(
        json!({"checksum":checksum,"registry_version":RegistryV1::VERSION,"values":plan.values(),"writes":false}),
    )
}

async fn apply(
    path: &str,
    checksum: &str,
    epoch: &str,
    operation: &str,
    actor: &str,
) -> Result<Value> {
    let (plan, expected) = from_file(path)?;
    if expected != checksum {
        return Err("seed plan checksum mismatch");
    }
    let epoch = parse_id(epoch)?;
    let operation_id = parse_id(operation)?;
    let actor = parse_id(actor)?;
    let database = super::database_name()?;
    let uri =
        operator::read(&operator::CHRONO_MONGODB_URI).map_err(|_| "database URI is required")?;
    let mut options = ClientOptions::parse(uri)
        .await
        .map_err(|_| "database configuration")?;
    options.server_selection_timeout = Some(IO);
    options.connect_timeout = Some(IO);
    let client = Client::with_options(options).map_err(|_| "database configuration")?;
    let store = MongoRuntimeSwitchStore::connect(client.database(&database))
        .await
        .map_err(|_| "runtime switch schema or database is unavailable")?;
    match plan
        .initialize(
            &store,
            ChangeId {
                epoch,
                operation_id,
            },
            SubjectId::new(actor.to_string()),
        )
        .await
    {
        Ok(receipt) => Ok(
            json!({"outcome":"committed","revision":receipt.version.revision,"operation_id":operation_id,"epoch":epoch}),
        ),
        Err(layer2_core::runtime_switches::SwitchFailure::Unknown(_)) => Ok(
            json!({"outcome":"unknown","operation_id":operation_id,"epoch":epoch,"verification_passed":false}),
        ),
        Err(_) => Err("seed could not be committed for this operation"),
    }
}

fn parse_id(text: &str) -> Result<Uuid> {
    let id = Uuid::parse_str(text).map_err(|_| "seed identity must be an opaque UUID")?;
    if id.is_nil() {
        return Err("seed identity must be an opaque UUID");
    }
    Ok(id)
}
