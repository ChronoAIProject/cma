use std::fmt;

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    options::{Hint, IndexOptions, ReadConcern, ReadPreference},
    Database, IndexModel,
};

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
        id: "atomic-lifecycle-revive-drain-index-v1",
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
    if index_ready(db).await? {
        return Ok(());
    }
    let manifest = bootstrap_manifest(db).await?;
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
            row.remove("_id")
                .ok_or(ReviveDrainError::MissingRowIdentifier)?,
        );
    }
    if row_ids.is_empty() {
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
    crate::tests::grant_fixture_operator(&db, super::LEDGER).await;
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
    let release = Release {
        source: &"a".repeat(40),
        image: &format!(
            "example.invalid/cma-agent-manager@sha256:{}",
            "b".repeat(64)
        ),
    };
    assert_eq!(
        apply(&runner, &manifest.checksum(), release)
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
        apply(
            &runner,
            &manifest.checksum(),
            Release {
                source: &"a".repeat(40),
                image: &format!(
                    "example.invalid/cma-agent-manager@sha256:{}",
                    "b".repeat(64)
                ),
            }
        )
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
