//! Explicit prepare/promote operations for the allocated evidence writer.
use crate::store::{
    agent_ownership::MEMBERS,
    billing_authority::{
        format_v1, read_compatible,
        usage_writer::{self, Writer},
    },
    durability::majority_collection,
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    settings::SETTINGS,
    transaction_terminal::GuardedTerminal as _,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io::Read, time::Duration};

#[cfg(test)]
mod tests;

type Result<T> = super::super::Result<T>;
pub(super) const ID: &str = "am-allocated-usage-writer-v1";
const IO: Duration = Duration::from_secs(5);
const MAX_MEMBERS: usize = 128;
const MAX_PROOF_BYTES: u64 = 32 * 1024;

pub(super) async fn command(arguments: &[String]) -> Result<Value> {
    let args: Vec<_> = arguments.iter().map(String::as_str).collect();
    if args == ["--migration-plan", ID] {
        return Ok(
            json!({"migration":ID,"allocated_writer_version":1,"minimum_reader":1,
            "writes":false,"activation":false,"promotion_requires":["authenticated_c0","complete_replica_reader_proof"]}),
        );
    }
    let action = match args.as_slice() {
        ["--migration-status", ID] => false,
        ["--migration-prepare", ID] | ["--migration-promote", ID, _] => true,
        ["--print-migration-role", ID] => {
            return Ok(
                serde_json::to_value(role(&super::super::migration_database_name()?, true))
                    .map_err(|_| "allocated writer role encoding")?,
            );
        }
        _ => return Err("invalid allocated writer migration invocation"),
    };
    tokio::time::timeout(Duration::from_secs(30), execute(&args, action))
        .await
        .map_err(|_| "allocated writer migration deadline")?
}

fn role(database: &str, apply: bool) -> Document {
    doc! {"createRole":"cma_am_allocated_usage_writer","roles":[],
    "privileges":[
        {"resource":{"db":database,"collection":SETTINGS},
            "actions":if apply { vec!["find","insert","update"] } else { vec!["find"] }},
        {"resource":{"db":database,"collection":MEMBERS},"actions":["find"]},
    ]}
}

async fn execute(args: &[&str], apply: bool) -> Result<Value> {
    let name = super::super::migration_database_name()?;
    let client = super::super::migration_client(&name).await?;
    let database = client.database(&name);
    let authority = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "allocated writer migration authority unavailable")?;
    cma_service_auth::mongodb_authority::verify_shared_schema(
        &authority,
        &name,
        &role(&name, apply),
    )
    .map_err(|_| "allocated writer migration authority insufficient")?;
    let writer = read_compatible(&database)
        .await
        .map_err(|_| "allocated writer floor unavailable")?;
    let mut changed = false;
    match args {
        ["--migration-prepare", ID] if writer == Writer::Legacy => {
            mutate(&database, None).await?;
            changed = true;
        }
        ["--migration-promote", ID, proof_path] => {
            let proof = read_proof(proof_path)?;
            let config = crate::config::UsageExportConfig::from_lookup(
                &mut crate::config::migration_lookup()
                    .map_err(|_| "usage export configuration unavailable")?,
            )
            .map_err(|_| "usage export configuration invalid")?
            .ok_or("usage export is disabled")?;
            let destination = config.destination();
            if config.client_credentials.is_none() {
                return Err("allocated writer promotion requires OAuth client credentials");
            }
            changed = promote(
                &database,
                &writer,
                &proof,
                &destination,
                crate::sandbox_usage_export::verify_v2_receiver(&config),
            )
            .await?;
        }
        _ => {}
    }
    let writer = read_compatible(&database)
        .await
        .map_err(|_| "allocated writer floor unavailable")?;
    Ok(status(&writer, changed))
}

async fn promote(
    database: &Database,
    writer: &Writer,
    proof: &Proof,
    destination: &str,
    receiver: impl std::future::Future<Output = std::result::Result<(), String>>,
) -> Result<bool> {
    match writer {
        Writer::V2 {
            destination: existing,
        } if existing == destination => return Ok(false),
        Writer::V2 { .. } => return Err("allocated writer destination changed"),
        Writer::Legacy => return Err("allocated writer preparation is required"),
        Writer::Prepared => {}
    }
    receiver
        .await
        .map_err(|_| "allocated writer requires authenticated C0 support")?;
    mutate(database, Some((proof, destination))).await?;
    Ok(true)
}

fn status(writer: &Writer, changed: bool) -> Value {
    let version = if matches!(writer, Writer::V2 { .. }) {
        2
    } else {
        1
    };
    json!({"migration":ID,"allocated_writer_version":version,"minimum_reader":version,
        "prepared":*writer != Writer::Legacy,"writes":changed,"activation":false})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fleet {
    schema_version: u8,
    build_sha: String,
    observed_at_ms: i64,
    replicas: BTreeSet<String>,
}

struct Proof {
    fleet: Fleet,
    digest: String,
}

fn read_proof(path: &str) -> Result<Proof> {
    let file = std::fs::File::open(path).map_err(|_| "reader qualification unavailable")?;
    parse_proof(file, option_env!("CHRONO_BUILD_SHA"))
}

fn parse_proof(reader: impl Read, expected_build: Option<&str>) -> Result<Proof> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_PROOF_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "reader qualification unavailable")?;
    if bytes.len() as u64 > MAX_PROOF_BYTES {
        return Err("reader qualification too large");
    }
    let fleet: Fleet =
        serde_json::from_slice(&bytes).map_err(|_| "reader qualification malformed")?;
    if fleet.schema_version != 1
        || fleet.replicas.is_empty()
        || fleet.replicas.len() > MAX_MEMBERS
        || fleet.build_sha.len() != 40
        || Some(fleet.build_sha.as_str()) != expected_build
    {
        return Err("reader qualification is for another release or incomplete fleet");
    }
    Ok(Proof {
        fleet,
        digest: format!("{:x}", Sha256::digest(bytes)),
    })
}

async fn require_fleet(
    database: &Database,
    session: &mut ClientSession,
    fleet: &Fleet,
) -> Result<()> {
    let members = database.collection::<Document>(MEMBERS);
    let mut cursor = members
        .find(doc! {"$expr":{"$or":[
            {"$ne":[{"$type":"$expires_at"},"date"]},
            {"$gt":["$expires_at","$$NOW"]}
        ]}})
        .projection(
            doc! {"_id":1, "allocated_usage_reader":1, "allocated_usage_reader_build":1,
            "expires_at":1, "now":"$$NOW"},
        )
        .limit((MAX_MEMBERS + 1) as i64)
        .max_time(IO)
        .session(&mut *session)
        .await
        .map_err(|_| "allocated writer reader inventory unavailable")?;
    let mut observed = BTreeSet::new();
    while let Some(row) = cursor
        .next(&mut *session)
        .await
        .transpose()
        .map_err(|_| "allocated writer reader inventory unavailable")?
    {
        let now = row
            .get_datetime("now")
            .map_err(|_| "reader clock missing")?
            .timestamp_millis();
        if row.get_datetime("expires_at").is_err()
            || !now
                .checked_sub(fleet.observed_at_ms)
                .is_some_and(|age| (0..=60_000).contains(&age))
            || row.get_i64("allocated_usage_reader").ok() != Some(2)
            || row.get_str("allocated_usage_reader_build").ok() != Some(&fleet.build_sha)
        {
            return Err("allocated writer reader floor is unqualified");
        }
        observed.insert(
            row.get_str("_id")
                .map_err(|_| "reader identity malformed")?
                .to_owned(),
        );
    }
    // The release operator supplies the full deployment inventory. Mongo
    // independently checks every live process and its reported reader build.
    if observed != fleet.replicas {
        return Err("allocated writer live replica inventory changed");
    }
    Ok(())
}

async fn mutate(database: &Database, promotion: Option<(&Proof, &str)>) -> Result<()> {
    let mut session = database
        .client()
        .start_session()
        .await
        .map_err(|_| "allocated writer transaction unavailable")?;
    start_transaction(&mut session)
        .await
        .map_err(|_| "allocated writer transaction unavailable")?;
    let result = if let Some((proof, destination)) = promotion {
        async {
            require_fleet(database, &mut session, &proof.fleet).await?;
            usage_writer::promote(database, &mut session, destination, &proof.digest)
                .await
                .map_err(|_| "allocated writer promotion precondition changed")
        }
        .await
    } else {
        prepare(database, &mut session).await
    };
    if let Err(error) = result {
        session
            .abort_guarded()
            .await
            .map_err(|_| "allocated writer transaction abort unavailable")?;
        return Err(error);
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        _ => Err("allocated writer commit unavailable, inspect migration status"),
    }
}

async fn prepare(database: &Database, session: &mut ClientSession) -> Result<()> {
    let rows = majority_collection::<Document>(database, SETTINGS);
    for row in format_v1::proposed_documents()
        .into_iter()
        .chain([usage_writer::preparation()])
    {
        rows.update_one(row.clone(), doc! {"$setOnInsert":row})
            .upsert(true)
            .session(&mut *session)
            .await
            .map_err(|_| "allocated writer preparation conflict")?;
    }
    Ok(())
}
