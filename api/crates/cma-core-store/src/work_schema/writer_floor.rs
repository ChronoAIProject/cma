//! Persistent rollback floor, independent of aggregate and custody cleanup.
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    ClientSession, Collection,
};

pub const COLLECTION: &str = "sandbox_credentials";
const FLOOR: &str = "ordinary-work-writer-floor-v1";
const RUNTIME_MIGRATION_FLOOR: &str = "runtime-migration-writer-floor-v1";
const RUNTIME_IMAGE_ORIGIN_FLOOR: &str = "runtime-image-origin-writer-floor-v1";
const MANAGED_MACHINE_ORIGIN_FLOOR: &str = "managed-machine-origin-writer-floor-v1";

pub async fn verify(
    database: &mongodb::Database,
    renewed_version: i64,
    migration_version: i64,
    image_origin_version: i64,
    machine_origin_version: i64,
    any_version: impl AsyncFn(&'static str, Document) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    let rows = database.collection::<Document>(COLLECTION);
    if any_version(
        COLLECTION,
        doc! {"document_schema_version":renewed_version,"_id":{"$nin":[FLOOR,RUNTIME_MIGRATION_FLOOR,RUNTIME_IMAGE_ORIGIN_FLOOR,MANAGED_MACHINE_ORIGIN_FLOOR]}},
    )
    .await?
    {
        return Err(StoreError::Malformed(
            "credential writer floor is not recognized".into(),
        ));
    }
    if let Some(row) = rows
        .find_one(doc! {"_id":FLOOR})
        .await
        .map_err(|_| StoreError::Unavailable("credential writer floor unavailable".into()))?
    {
        if row != floor_document() {
            return Err(StoreError::Malformed(
                "credential writer floor is not recognized".into(),
            ));
        }
    } else {
        // Loss or downgrade of the sentinel cannot make existing protected
        // work or an unresolved issuance look like a never-activated database.
        let issuance = database
            .collection::<Document>("sandbox_credential_issuance")
            .find_one(doc! {})
            .hint(Hint::Name("_id_".into()))
            .projection(doc! {"_id": 1})
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(|_| StoreError::Unavailable("work writer floor unavailable".into()))?;
        if issuance.is_some()
            || has_version(&any_version, "sandboxes", renewed_version).await?
            || has_version(&any_version, "workspaces", renewed_version).await?
        {
            return Err(StoreError::Malformed(
                "retained work writer floor is missing".into(),
            ));
        }
    }
    let migration_floor = rows
        .find_one(doc! {"_id":RUNTIME_MIGRATION_FLOOR})
        .await
        .map_err(|_| {
            StoreError::Unavailable("runtime migration writer floor unavailable".into())
        })?;
    match migration_floor {
        Some(row) if row == runtime_migration_floor_document() => {}
        Some(_) => {
            return Err(StoreError::Malformed(
                "runtime migration writer floor is not recognized".into(),
            ))
        }
        None => {
            if has_version(&any_version, "sandboxes", migration_version).await? {
                return Err(StoreError::Malformed(
                    "runtime migration writer floor is missing".into(),
                ));
            }
        }
    }
    for (id, envelope, expected) in [
        (
            RUNTIME_IMAGE_ORIGIN_FLOOR,
            image_origin_version,
            runtime_image_origin_floor_document(),
        ),
        (
            MANAGED_MACHINE_ORIGIN_FLOOR,
            machine_origin_version,
            managed_machine_origin_floor_document(),
        ),
    ] {
        verify_image_floor(&any_version, &rows, id, envelope, expected).await?;
    }
    Ok(())
}

async fn has_version(
    any_version: &impl AsyncFn(&'static str, Document) -> Result<bool, StoreError>,
    collection: &'static str,
    version: i64,
) -> Result<bool, StoreError> {
    any_version(collection, doc! {"document_schema_version": version}).await
}

async fn verify_image_floor(
    any_version: &impl AsyncFn(&'static str, Document) -> Result<bool, StoreError>,
    rows: &Collection<Document>,
    id: &str,
    envelope: i64,
    expected: Document,
) -> Result<(), StoreError> {
    match rows
        .find_one(doc! {"_id": id})
        .await
        .map_err(|_| image_origin_unavailable())?
    {
        Some(row) if row == expected => Ok(()),
        Some(_) => Err(StoreError::Malformed(format!("{id} is not recognized"))),
        None => {
            if has_version(any_version, "sandboxes", envelope).await? {
                return Err(StoreError::Malformed(format!("{id} is missing")));
            }
            Ok(())
        }
    }
}

fn image_origin_unavailable() -> StoreError {
    StoreError::Unavailable("runtime image origin writer floor unavailable".into())
}

fn floor_document() -> Document {
    // This known collection is checked by old binaries at startup. The sentinel
    // survives aggregate deletion, so rolling back cannot erase the writer floor.
    doc! {"_id":FLOOR,"document_schema_version":3_i64,"protocol":"ordinary-work-renewed-v1"}
}

pub async fn retain_rows(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    if rows
        .find_one(floor_document())
        .session(&mut *session)
        .await?
        .is_some()
    {
        return Ok(());
    }
    rows.update_one(floor_document(), doc! {"$setOnInsert":floor_document()})
        .upsert(true)
        .session(session)
        .await?;
    Ok(())
}

fn runtime_migration_floor_document() -> Document {
    // A separate index key lets this floor coexist with the ordinary-work
    // marker (no generation) and the turn-timeout marker (generation -1).
    // The v3 marker still fences rollback after the last migrated Sandbox retires.
    doc! {"_id":RUNTIME_MIGRATION_FLOOR,"document_schema_version":3_i64,"protocol":"custom-runtime-authority-v1",
    "generation":-2_i64}
}

pub async fn retain_runtime_migration(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    rows.update_one(
        runtime_migration_floor_document(),
        doc! {"$setOnInsert":runtime_migration_floor_document()},
    )
    .upsert(true)
    .session(session)
    .await?;
    Ok(())
}

fn runtime_image_origin_floor_document() -> Document {
    doc! {"_id":RUNTIME_IMAGE_ORIGIN_FLOOR,"document_schema_version":3_i64,
    "protocol":"runtime-image-origin-v1","generation":-3_i64}
}

fn managed_machine_origin_floor_document() -> Document {
    doc! {"_id":MANAGED_MACHINE_ORIGIN_FLOOR,"document_schema_version":3_i64,
    "protocol":"managed-machine-origin-v1","generation":-4_i64}
}

pub async fn retain_runtime_image_origin(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    retain_image_floor(rows, session, runtime_image_origin_floor_document()).await
}

pub async fn retain_managed_machine_origin(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    retain_image_floor(rows, session, managed_machine_origin_floor_document()).await
}

async fn retain_image_floor(
    rows: &Collection<Document>,
    session: &mut ClientSession,
    floor: Document,
) -> Result<(), mongodb::error::Error> {
    if rows
        .find_one(floor.clone())
        .session(&mut *session)
        .await?
        .is_none()
    {
        rows.update_one(floor.clone(), doc! {"$setOnInsert":floor})
            .upsert(true)
            .session(session)
            .await?;
    }
    Ok(())
}
