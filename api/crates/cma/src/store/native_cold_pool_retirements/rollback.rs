//! Read-only rollback evidence from a snapshot ordered after revocation.
use futures_util::TryStreamExt;
use layer2_core::StoreError;
use layer3_adapter::{
    agent_sandbox::{ColdPoolAuditEvidence, ColdPoolAuditProof, ColdPoolOperation},
    HomeVolumeScope,
};
use mongodb::{
    bson::{doc, DateTime, Timestamp},
    options::{ReadPreference, SelectionCriteria},
};
use serde::Serialize;
use std::{fs::File, io::Read};

use crate::config::effective::operator;

use super::{
    journal::attempts,
    malformed,
    mutation_mode::{authority, authority_id},
    unavailable, MongoColdPoolRetirements, MutationMode, Phase, COLLECTION,
};

#[derive(Debug, Serialize)]
pub(crate) struct Receipt {
    deployment: String,
    scope: HomeVolumeScope,
    discovery_epoch: i64,
    revocation_time: Timestamp,
    snapshot_time: Timestamp,
    attempts: Vec<AttemptReceipt>,
    legacy_rows: usize,
    foreign_scope_pending_rows: usize,
}

#[derive(Debug, Serialize)]
struct AttemptReceipt {
    audit_id: String,
    operation: ColdPoolOperation,
    object_uid: String,
    resolution: &'static str,
    initial_observation_sha256: Option<String>,
    response_sha256: Option<String>,
    absence_confirmed_at: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audit_proof: Option<ColdPoolAuditProof>,
}

impl Receipt {
    pub(crate) fn clear(&self) -> bool {
        self.legacy_rows == 0
            && self.foreign_scope_pending_rows == 0
            && self
                .attempts
                .iter()
                .all(|entry| entry.resolution != "pending")
    }
}

impl MongoColdPoolRetirements {
    pub(crate) async fn rollback_receipt(
        &self,
        scope: &HomeVolumeScope,
        epoch: i64,
        revocation_time: Timestamp,
        snapshot_time: Timestamp,
        audit: Option<&ColdPoolAuditEvidence>,
    ) -> Result<Receipt, StoreError> {
        if epoch <= 0 || revocation_time.time == 0 || snapshot_time < revocation_time {
            return Err(malformed());
        }
        if audit.is_some_and(|evidence| !evidence.matches_scope(scope)) {
            return Err(unavailable("verify scoped cold pool audit evidence"));
        }
        let select = SelectionCriteria::ReadPreference(ReadPreference::Primary);
        let concern = doc! {"level":"snapshot","atClusterTime":snapshot_time};
        let auth_id = authority_id(scope)?;
        let observed = self
            .database
            .run_command(doc! {
                "find": COLLECTION, "filter": {"_id": &auth_id, "journal_deployment": &self.deployment},
                "limit": 1, "singleBatch": true, "maxTimeMS": 5000_i64, "readConcern": &concern,
            })
            .selection_criteria(select.clone())
            .await
            .map_err(|_| unavailable("read cold pool rollback authority snapshot"))?;
        let rows = observed
            .get_document("cursor")
            .and_then(|cursor| cursor.get_array("firstBatch"))
            .map_err(|_| malformed())?;
        let Some(observed) = rows
            .first()
            .and_then(|row| row.as_document())
            .and_then(authority)
        else {
            return Err(malformed());
        };
        if observed.epoch != epoch || observed.mode != (MutationMode::Discovery {}) {
            return Err(unavailable(
                "verify cold pool discovery epoch in the snapshot",
            ));
        }
        let scope_value = auth_id.get("mutation_scope").ok_or_else(malformed)?;
        let mut rows = self
            .database
            .run_cursor_command(doc! {
                "find": COLLECTION, "filter": {
                    "_id.deployment": &self.deployment, "_id.leader": {"$ne":true},
                },
                "sort": {"_id":1}, "batchSize": 100, "maxTimeMS":5000_i64, "readConcern": concern,
            })
            .selection_criteria(select)
            .await
            .map_err(|_| unavailable("open cold pool rollback journal snapshot"))?;
        let mut receipt = Receipt {
            deployment: self.deployment.clone(),
            scope: scope.clone(),
            discovery_epoch: epoch,
            revocation_time,
            snapshot_time,
            attempts: vec![],
            legacy_rows: 0,
            foreign_scope_pending_rows: 0,
        };
        while let Some(row) = rows
            .try_next()
            .await
            .map_err(|_| unavailable("read cold pool rollback journal snapshot"))?
        {
            let retirement = self.decode(row.clone())?;
            if !row.contains_key("journal_version") {
                receipt.legacy_rows += usize::from(retirement.phase != Phase::Complete);
                continue;
            }
            if row.get_i64("journal_version").ok() != Some(1) {
                return Err(malformed());
            }
            let history = attempts(&row, &retirement.binding)?;
            if let Some(value) = row.get("journal_scope") {
                if value != scope_value {
                    receipt.foreign_scope_pending_rows += usize::from(
                        retirement.phase != Phase::Complete
                            || history.iter().any(|entry| !entry.settled),
                    );
                    continue;
                }
            } else if !history.is_empty() {
                return Err(malformed());
            }
            for entry in history {
                if entry.authorization_epoch >= epoch {
                    return Err(malformed());
                }
                let audit_proof = if entry.settled {
                    None
                } else {
                    audit
                        .and_then(|evidence| {
                            evidence.verify_attempt(
                                scope,
                                &self.deployment,
                                &entry.principal,
                                &retirement.binding,
                                &entry.request,
                            )
                        })
                        .filter(|proof| {
                            entry.response.as_ref().is_none_or(|response| {
                                proof.agrees_with_acknowledgement(response, entry.request.operation)
                            })
                        })
                };
                let resolution = if let Some(proof) = &audit_proof {
                    if proof.applied {
                        "audit_applied"
                    } else {
                        "audit_rejected"
                    }
                } else if !entry.settled {
                    "pending"
                } else if entry.accepted(entry.request.operation) {
                    "applied"
                } else {
                    "rejected"
                };
                receipt.attempts.push(AttemptReceipt {
                    audit_id: entry.request.audit_id,
                    operation: entry.request.operation,
                    object_uid: entry
                        .request
                        .operation
                        .name_uid(&retirement.binding)
                        .1
                        .into(),
                    resolution,
                    initial_observation_sha256: entry
                        .initial_observation
                        .map(|response| response.body_sha256),
                    response_sha256: entry.response.map(|response| response.body_sha256),
                    absence_confirmed_at: entry.absence_confirmed_at,
                    audit_proof,
                });
            }
        }
        let live = self.linear_authority(scope).await?.ok_or_else(malformed)?;
        if !authority(&live).is_some_and(|value| {
            value.epoch == epoch
                && value.mode == (MutationMode::Discovery {})
                && value.principal == observed.principal
        }) {
            return Err(unavailable("cold pool rollback discovery epoch changed"));
        }
        Ok(receipt)
    }
}

pub(crate) async fn command(args: &[String]) -> bool {
    let [flag, rest @ ..] = args else {
        return false;
    };
    if flag != "--verify-cold-pool-rollback" {
        return false;
    }
    match run(rest).await {
        Ok(evidence) => {
            println!(
                "{}",
                serde_json::to_string(&evidence).expect("serializable rollback receipt")
            );
            if !evidence.clear() {
                std::process::exit(2);
            }
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
    true
}

async fn run(args: &[String]) -> Result<Receipt, StoreError> {
    let [deploy, scope, epoch, floor_seconds, floor_inc, snapshot_seconds, snapshot_inc, extra @ ..] =
        args
    else {
        return Err(usage());
    };
    let audit = match extra {
        [] => None,
        [flag, path] if flag == "--audit-evidence" => Some(read_audit(path)?),
        _ => return Err(usage()),
    };
    let time = |seconds: &str, increment: &str| -> Result<Timestamp, StoreError> {
        Ok(Timestamp {
            time: seconds.parse().map_err(|_| malformed())?,
            increment: increment.parse().map_err(|_| malformed())?,
        })
    };
    let scope = serde_json::from_value(serde_json::Value::String(scope.clone()))
        .map_err(|_| malformed())?;
    let uri = operator::read(&operator::CHRONO_MONGODB_URI)
        .map_err(|_| unavailable("read rollback Mongo URI"))?;
    let database = operator::read(&operator::CHRONO_MONGODB_DATABASE)
        .map_err(|_| unavailable("read rollback Mongo database"))?;
    let client = mongodb::Client::with_uri_str(uri)
        .await
        .map_err(|_| unavailable("connect to rollback Mongo database"))?;
    MongoColdPoolRetirements::open(&client.database(&database), deploy)
        .rollback_receipt(
            &scope,
            epoch.parse().map_err(|_| malformed())?,
            time(floor_seconds, floor_inc)?,
            time(snapshot_seconds, snapshot_inc)?,
            audit.as_ref(),
        )
        .await
}

fn usage() -> StoreError {
    unavailable("usage: --verify-cold-pool-rollback DEPLOYMENT SCOPE EPOCH REVOCATION_SECONDS REVOCATION_INCREMENT SNAPSHOT_SECONDS SNAPSHOT_INCREMENT [--audit-evidence PRIVATE_INPUT]")
}

fn read_audit(path: &str) -> Result<ColdPoolAuditEvidence, StoreError> {
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| unavailable("read cold pool audit evidence"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(unavailable(
            "cold pool audit evidence exceeds the size limit",
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| malformed())
}
