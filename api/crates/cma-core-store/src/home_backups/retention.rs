//! Publish fixed retention under the capture schedule's existing fenced write.
use cma_sandbox_domain::home_backup::retention::{retain_ready_points, ReadyPoint};
use cma_sandbox_domain::home_backup::{increment, HomeBackup, HomeBackupError};
use cma_types::{rfc3339_at, seconds_from_rfc3339};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::codec::{backup_document, read_backup, signed};
use super::retention_rules::{
    home_backup_history_cutoff, home_backup_history_query_limit, home_backup_history_row_allowed,
    home_backup_retention_target, HomeBackupRetentionTarget,
};
use super::{failed, malformed};
use crate::legacy_history::rules::legacy_history_match;

// formal: core — Apply the checked retention target to the incoming or exact historical row on the capture session. | home_backups::retention_rules::home_backup_retention_target
pub async fn publish(
    backups: &Collection<Document>,
    incoming: &mut HomeBackup,
    session: &mut ClientSession,
) -> Result<(), HomeBackupError> {
    let ready_at = incoming
        .cut
        .ready_at
        .as_deref()
        .ok_or(HomeBackupError::Invalid("ready point lacks time"))?;
    let seconds =
        seconds_from_rfc3339(ready_at).ok_or(HomeBackupError::Invalid("invalid ready time"))?;
    // Include the whole first Singapore day so an expired/deleted point still
    // prevents a later ready point from becoming the first one in that day.
    let cutoff = home_backup_history_cutoff(seconds);
    let cutoff = rfc3339_at(std::time::UNIX_EPOCH + std::time::Duration::from_secs(cutoff));
    let mut cursor = backups
        .find(doc! {
            "sandbox_id":&incoming.sandbox_id,
            // A replacement home starts a new history. Runtime generations and
            // boots can change while this exact home/source pair stays stable.
            "source.home_identity":&incoming.source.home_identity,
            "source.pvc_uid":&incoming.source.home_source_id,
            "cut.ready_at":{"$gte":cutoff},
            "_id":{"$ne":&incoming.id}
        })
        .limit(home_backup_history_query_limit())
        .session(&mut *session)
        .await
        .map_err(failed)?;
    let mut history = Vec::new();
    while let Some(row) = cursor
        .stream(&mut *session)
        .try_next()
        .await
        .map_err(failed)?
    {
        if !home_backup_history_row_allowed(history.len()) {
            return Err(HomeBackupError::Invalid(
                "ready history exceeds publication bound",
            ));
        }
        history.push(read_backup(row).map_err(malformed)?);
    }
    let points: Vec<_> = history
        .iter()
        .chain(std::iter::once(&*incoming))
        .map(|value| {
            Ok(ReadyPoint {
                backup_id: value.id.clone(),
                ready_at: value
                    .cut
                    .ready_at
                    .clone()
                    .ok_or(HomeBackupError::Invalid("ready history lacks time"))?,
            })
        })
        .collect::<Result<_, HomeBackupError>>()?;
    for decision in retain_ready_points(&points)? {
        let previous = match home_backup_retention_target(
            &decision.backup_id,
            &incoming.id,
            &history,
            &decision.retention,
        )? {
            HomeBackupRetentionTarget::Incoming => {
                incoming.retention = decision.retention;
                continue;
            }
            HomeBackupRetentionTarget::Skip => continue,
            HomeBackupRetentionTarget::Replace(previous) => previous,
        };
        let mut updated = previous.clone();
        updated.retention = decision.retention;
        updated.revision = increment(previous.revision)?;
        let result = backups
            .replace_one(
                doc! {
                    "_id":&previous.id,"state":"ready","lease":mongodb::bson::Bson::Null,
                    "revision":signed(previous.revision).map_err(malformed)?
                },
                backup_document(&updated).map_err(malformed)?,
            )
            .session(&mut *session)
            .await
            .map_err(failed)?;
        if !legacy_history_match(result.matched_count) {
            return Err(HomeBackupError::Conflict);
        }
    }
    incoming.validate()
}
