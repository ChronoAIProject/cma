use std::fmt;

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    options::{Hint, IndexOptions, ReadConcern, ReadPreference},
    Database, IndexModel,
};

use crate::convergence_rules::{needs_revive_bootstrap, revive_drained, revive_row_identifier};

const INDEX: &str = "sandboxes_maintenance_page";

/// The existing status page index is provisioned by the startup schema migration.
pub fn revive_drain_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! {"status": 1, "_id": 1})
        .options(IndexOptions::builder().name(INDEX.to_owned()).build())
        .build()
}

fn missing_predecessor_filter() -> Document {
    doc! {
        "status": "reviving",
        "op_lease.op_kind": "revive_sandbox",
        "op_revive_predecessor_operation": {"$exists": false},
    }
}

/// Provision the status index under its own migration receipt before the
/// existing lifecycle manifest can inspect or converge any historical rows.
pub(super) async fn bootstrap_manifest(db: &Database) -> crate::Result<crate::Manifest> {
    Ok(crate::Manifest {
        id: super::REVIVE_DRAIN_BOOTSTRAP_ID,
        prerequisites: &[],
        definition: "provision Sandbox status index for indexed Revive drain preflight",
        schema_fingerprint: crate::describe(register_index(db)).await?,
    })
}

async fn register_index(db: &Database) -> crate::Result<()> {
    crate::indexes(
        db,
        super::convergence::SANDBOXES,
        vec![revive_drain_index()],
    )
    .await
    .map_err(crate::database_error)
}

pub(super) async fn index_ready(db: &Database) -> crate::Result<bool> {
    crate::inspect(register_index(db)).await
}

pub(super) async fn bootstrap(
    runner: &crate::Runner,
    release: &crate::Release<'_>,
) -> crate::Result<()> {
    let db = &runner.db;
    let manifest = bootstrap_manifest(db).await?;
    let status = runner.status(manifest).await?;
    if !needs_revive_bootstrap(
        status["active"].as_str(),
        manifest.id,
        index_ready(db).await?,
    ) {
        return Ok(());
    }
    runner
        .apply(
            manifest,
            &manifest.checksum(),
            crate::Release {
                source: release.source,
                image: release.image,
            },
            || index_ready(db),
            || register_index(db),
        )
        .await?;
    Ok(())
}

/// A numbered Revive admitted by an older writer has lost its previous
/// parent's operation identity. Require that cohort to drain before cutover.
#[derive(Debug)]
pub enum ReviveDrainError {
    Read(mongodb::error::Error),
    MissingRowIdentifier,
    MissingPredecessorEvidence { row_ids: Vec<Bson> },
}

impl fmt::Display for ReviveDrainError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(_) => write!(output, "Numbered Revive drain verification failed"),
            Self::MissingRowIdentifier => {
                write!(output, "Numbered Revive drain row has no identifier")
            }
            Self::MissingPredecessorEvidence { row_ids } => write!(
                output,
                "Numbered Revive drain required for Sandbox rows {row_ids:?}"
            ),
        }
    }
}

impl std::error::Error for ReviveDrainError {}

pub async fn require_revive_predecessor_evidence(db: &Database) -> Result<(), ReviveDrainError> {
    let mut rows = db
        .collection::<Document>(super::convergence::SANDBOXES)
        .find(missing_predecessor_filter())
        .hint(Hint::Name(INDEX.into()))
        .projection(doc! {"_id": 1})
        .selection_criteria(ReadPreference::Primary.into())
        .read_concern(ReadConcern::majority())
        .max_time(crate::IO)
        .await
        .map_err(ReviveDrainError::Read)?;
    let mut row_ids = Vec::new();
    while let Some(mut row) = rows.try_next().await.map_err(ReviveDrainError::Read)? {
        row_ids.push(
            revive_row_identifier(row.remove("_id"))
                .map_err(|()| ReviveDrainError::MissingRowIdentifier)?,
        );
    }
    if revive_drained(row_ids.len()) {
        return Ok(());
    }
    row_ids.sort_by_key(Bson::to_string);
    Err(ReviveDrainError::MissingPredecessorEvidence { row_ids })
}

/// The migration runner exposes a static error contract. Keep the typed
/// refusal and exact row identities in its diagnostics.
pub(super) async fn enforce(db: &Database) -> crate::Result<()> {
    require_revive_predecessor_evidence(db)
        .await
        .map_err(|error| {
            tracing::error!(%error, "Lifecycle migration preflight refused");
            "numbered Revive drain verification refused"
        })
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn numbered_revive_drain_refuses_missing_admission_evidence() {
    use super::{apply, plan, runner, MIGRATION_ID};
    use crate::Release;

    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(super::convergence::SANDBOXES);
    let numbered = doc! {"op_id":"fixture-revive", "op_kind":"revive_sandbox", "op_fence":17_i64};
    sandboxes.insert_many([
        doc! {"_id":"missing-a", "status":"reviving", "op_lease": &numbered},
        doc! {"_id":"missing-b", "status":"reviving", "op_lease": &numbered},
        doc! {"_id":"current", "status":"reviving", "op_lease": &numbered, "op_revive_predecessor_operation": Bson::Null},
        doc! {"_id":"legacy", "status":"reviving"},
        doc! {"_id":"terminal", "status":"active", "op_lease": &numbered},
    ]).await.unwrap();
    for offset in (0..49_995).step_by(1_000) {
        let batch = (offset..(offset + 1_000).min(49_995)).map(|id| {
            doc! {"_id": format!("historical-{id:05}"), "status": "paused"}
        });
        sandboxes.insert_many(batch).await.unwrap();
    }
    assert_eq!(sandboxes.count_documents(doc! {}).await.unwrap(), 50_000);
    let runner = runner(&db).await.unwrap();
    runner
        .activate("fixture cutover drained writers")
        .await
        .unwrap();
    let manifest = runner.manifest(MIGRATION_ID).unwrap();
    assert!(!index_ready(&db).await.unwrap());
    let plan_before = plan(&runner).await.unwrap();
    assert_eq!(plan_before["postcondition_ready"], false);
    assert_eq!(
        plan_before["revive_drain_preflight"],
        "index_bootstrap_required"
    );
    assert!(!index_ready(&db).await.unwrap());
    let checksum = manifest.checksum();
    let service = super::SERVICE;
    let invalid_image = format!("example.invalid/{service}:fixture");
    let invalid_release = || Release {
        source: "fixture-source",
        image: &invalid_image,
    };
    for (supplied_checksum, expected) in [
        ("invalid", "manifest checksum mismatch"),
        (
            checksum.as_str(),
            "migration requires the service's immutable release identity",
        ),
    ] {
        assert_eq!(
            apply(&runner, supplied_checksum, invalid_release())
                .await
                .unwrap_err(),
            expected,
        );
    }
    assert!(!index_ready(&db).await.unwrap());
    assert!(!runner
        .completed(bootstrap_manifest(&db).await.unwrap())
        .await
        .unwrap());

    let valid_source = "a".repeat(40);
    let valid_digest = "b".repeat(64);
    let valid_image = format!("example.invalid/{service}@sha256:{valid_digest}");
    let valid_release = || Release {
        source: &valid_source,
        image: &valid_image,
    };
    assert_eq!(
        apply(&runner, &manifest.checksum(), valid_release())
            .await
            .unwrap_err(),
        "numbered Revive drain verification refused"
    );
    assert!(index_ready(&db).await.unwrap());
    assert!(!runner.completed(manifest).await.unwrap());
    assert!(runner
        .completed(bootstrap_manifest(&db).await.unwrap())
        .await
        .unwrap());
    let explain = db.run_command(doc! {
        "explain": {"find": super::convergence::SANDBOXES, "filter": missing_predecessor_filter(), "projection": {"_id": 1}, "hint": INDEX},
        "verbosity": "executionStats",
    }).await.unwrap();
    let winning_plan = explain
        .get_document("queryPlanner")
        .unwrap()
        .get_document("winningPlan")
        .unwrap()
        .to_string();
    assert!(
        winning_plan.contains("IXSCAN") && winning_plan.contains(INDEX),
        "{winning_plan}"
    );
    assert!(!winning_plan.contains("COLLSCAN"), "{winning_plan}");
    let stats = explain.get_document("executionStats").unwrap();
    let examined = stats
        .get_i64("totalDocsExamined")
        .or_else(|_| stats.get_i32("totalDocsExamined").map(i64::from))
        .unwrap();
    assert_eq!(examined, 4);
    let error = require_revive_predecessor_evidence(&db).await.unwrap_err();
    assert!(
        matches!(&error, ReviveDrainError::MissingPredecessorEvidence { row_ids }
        if *row_ids == vec![Bson::from("missing-a"), Bson::from("missing-b")])
    );
    assert!(error.to_string().contains("missing-a"));
    assert!(error.to_string().contains("missing-b"));
    assert_eq!(
        plan(&runner).await.unwrap_err(),
        "numbered Revive drain verification refused"
    );
    assert_eq!(
        apply(&runner, &checksum, invalid_release())
            .await
            .unwrap_err(),
        "migration requires the service's immutable release identity",
    );
    assert_eq!(
        apply(&runner, &manifest.checksum(), valid_release())
            .await
            .unwrap_err(),
        "numbered Revive drain verification refused"
    );
    assert_eq!(
        sandboxes
            .count_documents(doc! {"status":"reviving"})
            .await
            .unwrap(),
        4
    );
    sandboxes
        .update_many(
            doc! {"_id":{"$in":["missing-a","missing-b"]}},
            doc! {"$set":{"status":"paused"}},
        )
        .await
        .unwrap();
    require_revive_predecessor_evidence(&db).await.unwrap();
    db.drop().await.unwrap();
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn revive_drain_bootstrap_resumes_active_index_receipts() {
    use super::runner;
    use crate::Release;
    use mongodb::bson::DateTime;

    for uncertain in [false, true] {
        let db = crate::tests::fixture().await;
        let runner = runner(&db).await.unwrap();
        runner
            .activate("fixture cutover drained writers")
            .await
            .unwrap();
        let manifest = bootstrap_manifest(&db).await.unwrap();
        let release = || {
            Release {
            source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        }
        };
        let lease = runner.claim(manifest, &release(), false).await.unwrap();
        let effect = "fixture-index-effect";
        if uncertain {
            runner
                .begin_effect(
                    &lease,
                    effect,
                    "createIndexes",
                    &doc! {"createIndexes": super::convergence::SANDBOXES},
                )
                .await
                .unwrap();
            // Model a server-side acknowledgement that the old worker never records.
            db.collection::<Document>(super::convergence::SANDBOXES)
                .create_index(revive_drain_index())
                .await
                .unwrap();
        } else {
            crate::effects::scope(runner.clone(), lease.clone(), register_index(&db))
                .await
                .unwrap();
        }
        assert!(index_ready(&db).await.unwrap());
        assert!(!runner.completed(manifest).await.unwrap());
        runner
            .rows
            .update_one(
                doc! {"_id":"runner"},
                doc! {"$set":{"expires_at":DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        if uncertain {
            let pending = runner.pending_effect().await.unwrap().unwrap();
            assert!(bootstrap(&runner, &release()).await.is_err());
            assert_eq!(runner.pending_effect().await.unwrap(), Some(pending));
            runner
                .reconcile(
                    manifest,
                    &lease.attempt,
                    lease.fence,
                    effect,
                    "fixture drained prior index request",
                )
                .await
                .unwrap();
        }
        bootstrap(&runner, &release()).await.unwrap();
        assert!(runner.completed(manifest).await.unwrap());
        assert!(runner.status(manifest).await.unwrap()["active"].is_null());
        assert!(runner.pending_effect().await.unwrap().is_none());
        assert!(index_ready(&db).await.unwrap());
        db.drop().await.unwrap();
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn revive_drain_bootstrap_adopts_preexisting_index_on_idle_ledger() {
    let db = crate::tests::fixture().await;
    db.collection::<Document>(super::convergence::SANDBOXES)
        .create_index(revive_drain_index())
        .await
        .unwrap();
    let runner = super::runner(&db).await.unwrap();
    let manifest = bootstrap_manifest(&db).await.unwrap();
    bootstrap(&runner, &crate::Release {
        source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    }).await.unwrap();
    assert!(!runner.completed(manifest).await.unwrap());
    assert!(runner.status(manifest).await.unwrap()["active"].is_null());
    require_revive_predecessor_evidence(&db).await.unwrap();
    db.drop().await.unwrap();
}
