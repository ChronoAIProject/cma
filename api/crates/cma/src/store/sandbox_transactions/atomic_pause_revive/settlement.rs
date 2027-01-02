use cma_core_store::retained_provider_readback::settlement_rules::{
    retained_readback_replay, settled_commit, staged_write, SettledCommit, StagedWrite,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{Bson, Document},
    ClientSession,
};

use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::sandbox_mongo::{commit_transaction, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;

use super::{db_unavailable, domain_error};

pub(super) struct PermitCommitEvidence<'a> {
    pub field: &'static str,
    pub permit: Bson,
    pub stop: Option<(&'static str, &'a Bson)>,
}

// formal: blocked — Compare the staged permit and any required stop with the actual BSON fields. | BSON equality | The caller passes this observation to retained_readback_replay with the original result and commit error. | store::sandbox_controls::atomic_pause_revive::settlement::tests::retained_unknown_commit_uses_one_exact_majority_row
fn permit_readback_observation(
    evidence: Option<&PermitCommitEvidence<'_>>,
    row: &Document,
) -> Option<(bool, Option<bool>)> {
    evidence.map(|evidence| {
        let permit_matches = row.get(evidence.field) == Some(&evidence.permit);
        let required_stop_matches = evidence
            .stop
            .map(|(field, expected)| row.get(field) == Some(expected));
        (permit_matches, required_stop_matches)
    })
}

#[cfg(test)]
pub(super) fn permit_readback_confirms(
    evidence: Option<&PermitCommitEvidence<'_>>,
    row: &Document,
) -> bool {
    cma_core_store::retained_provider_readback::settlement_rules::retained_permit_commit_matches(
        permit_readback_observation(evidence, row),
    )
}

impl MongoSandboxStore {
    // formal: blocked — Commit the staged write or abort, and causally read the row after an unknown commit. | Awaited MongoDB driver | staged_write selects commit or abort, settled_commit selects readback, and retained_readback_replay decides acceptance from the returned row. | store::sandbox_controls::atomic_pause_revive::settlement::tests::retained_unknown_commit_uses_one_exact_majority_row
    pub(super) async fn settle_retained_write<'a, T>(
        &self,
        session: &mut ClientSession,
        staged: Result<Confirmed<T>, ApplyError>,
        replay: impl FnOnce(&T) -> Result<(Document, Option<PermitCommitEvidence<'a>>), SandboxStoreError>,
    ) -> Result<Confirmed<T>, SandboxStoreError> {
        let value = match staged_write(staged) {
            StagedWrite::Commit(value) => value,
            StagedWrite::Abort(kept) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return kept.map_err(domain_error);
            }
        };
        match settled_commit(commit_transaction(session).await) {
            SettledCommit::Applied => Ok(Confirmed::Applied(value)),
            SettledCommit::ReadBack(error) => {
                let (query, evidence) = replay(&value)?;
                let row = self
                    .read_sandbox_operation_commit(session, query, error.clone())
                    .await?;
                retained_readback_replay(
                    permit_readback_observation(evidence.as_ref(), &row),
                    value,
                    error,
                )
                .map_err(db_unavailable)
            }
            SettledCommit::Unavailable(error) => Err(db_unavailable(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};
    use mongodb::{
        bson::{doc, serialize_to_bson},
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client,
    };
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
    async fn retained_unknown_commit_uses_one_exact_majority_row() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
        let name = format!("retained_commit_{}", uuid::Uuid::new_v4().simple());
        let observed = Arc::new(Mutex::new(Vec::<Document>::new()));
        let events = Arc::clone(&observed);
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if matches!(event.command_name.as_str(), "find" | "commitTransaction") {
                    events.lock().unwrap().push(event.command);
                }
            }
        }));
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let (sandbox, _, _, _) = store.admit_retained_pause_fixture().await;
        let predicate = doc! { "_id": sandbox.id.as_str() };
        let permit = RuntimeTransitionPermit {
            runtime: RuntimeHandle("runtime".into()),
            generation: 1,
            controller_uid: "controller".into(),
            resource_version: "original".into(),
            operation_id: "original-operation".into(),
            action: RuntimeTransitionAction::Resume,
        };
        let expected = serialize_to_bson(&permit).unwrap();
        let foreign = serialize_to_bson(&RuntimeTransitionPermit {
            resource_version: "foreign".into(),
            ..permit
        })
        .unwrap();
        for (stored, qualified) in [(&expected, true), (&foreign, false)] {
            let mut session = client.start_session().await.unwrap();
            crate::store::sandbox_mongo::start_transaction(&mut session)
                .await
                .unwrap();
            let update = store
                .sandboxes
                .update_one(
                    predicate.clone(),
                    doc! { "$set": { "op_runtime_transition_permit": stored.clone() } },
                )
                .session(&mut session)
                .await
                .unwrap();
            assert_eq!(update.matched_count, 1);
            observed.lock().unwrap().clear();
            admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": {"times": 5_i32},
                    "data": {
                        "appName": &name, "failCommands": ["commitTransaction"],
                        "writeConcernError": {
                            "code": 50_i32, "codeName": "MaxTimeMSExpired",
                            "errmsg": "ambiguous retained permit commit",
                        },
                    },
                })
                .await
                .unwrap();
            let result = store
                .settle_retained_write(
                    &mut session,
                    Ok(Confirmed::Applied("original result")),
                    |_| {
                        Ok((
                            predicate.clone(),
                            Some(PermitCommitEvidence {
                                field: "op_runtime_transition_permit",
                                permit: expected.clone(),
                                stop: None,
                            }),
                        ))
                    },
                )
                .await;
            admin
                .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
                .await
                .unwrap();
            if qualified {
                assert_eq!(result.unwrap(), Confirmed::Replayed("original result"));
            } else {
                assert!(matches!(
                    result,
                    Err(SandboxStoreError::Unavailable(error))
                        if error.contains("ambiguous retained permit commit")
                ));
            }
            let commands = std::mem::take(&mut *observed.lock().unwrap());
            let (read, attempts) = commands.split_last().unwrap();
            assert!(!attempts.is_empty());
            assert!(attempts
                .iter()
                .all(|command| command.contains_key("commitTransaction")));
            assert_eq!(read.get_str("find").unwrap(), "sandboxes");
            assert_eq!(read.get_document("filter").unwrap(), &predicate);
            let concern = read.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "majority");
            assert_eq!(
                concern.get_timestamp("afterClusterTime").unwrap(),
                session.operation_time().unwrap()
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}
