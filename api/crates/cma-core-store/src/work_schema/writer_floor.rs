//! Persistent rollback floor, independent of aggregate and custody cleanup.
use futures_util::future::BoxFuture;
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    ClientSession, Collection,
};

pub const COLLECTION: &str = "sandbox_credentials";

pub mod rules;
use rules::{
    retention_reads_before_upsert, startup_floor, writer_floor_record, StartupFloor, WriterFloor,
};

/// Verify the four supported floors in startup order using the caller's version index.
// formal: core — Refuse malformed floors and check protected work only for absent floors. | BSON and MongoDB driver | Preserve the indexed witness, short circuit order and exact per-floor refusals. Also decided by work_schema::writer_floor::rules::startup_floor. | work_schema::writer_floor::rules::writer_floor_record
pub async fn verify<'a>(
    database: &'a mongodb::Database,
    renewed_version: i64,
    migration_version: i64,
    image_origin_version: i64,
    machine_origin_version: i64,
    any_version: impl Fn(&'static str, Document) -> BoxFuture<'a, Result<bool, StoreError>>,
) -> Result<(), StoreError> {
    use WriterFloor::{ManagedMachineOrigin, Ordinary, RuntimeImageOrigin, RuntimeMigration};

    let rows = database.collection::<Document>(COLLECTION);
    let ordinary = writer_floor_record(Ordinary).id;
    let migration = writer_floor_record(RuntimeMigration).id;
    let image = writer_floor_record(RuntimeImageOrigin).id;
    let machine = writer_floor_record(ManagedMachineOrigin).id;
    if any_version(
        COLLECTION,
        doc! {"document_schema_version":renewed_version,"_id":{"$nin":[ordinary,migration,image,machine]}},
    )
    .await?
    {
        return Err(StoreError::Malformed(
            "credential writer floor is not recognized".into(),
        ));
    }
    let ordinary_row = rows
        .find_one(doc! {"_id":ordinary})
        .await
        .map_err(|_| StoreError::Unavailable("credential writer floor unavailable".into()))?;
    match observe_floor(Ordinary, ordinary_row) {
        StartupFloor::Accepted => {}
        StartupFloor::Malformed => {
            return Err(StoreError::Malformed(
                "credential writer floor is not recognized".into(),
            ));
        }
        StartupFloor::CheckProtectedRows => {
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
    }
    let migration_row = rows.find_one(doc! {"_id":migration}).await.map_err(|_| {
        StoreError::Unavailable("runtime migration writer floor unavailable".into())
    })?;
    match observe_floor(RuntimeMigration, migration_row) {
        StartupFloor::Accepted => {}
        StartupFloor::Malformed => {
            return Err(StoreError::Malformed(
                "runtime migration writer floor is not recognized".into(),
            ));
        }
        StartupFloor::CheckProtectedRows => {
            if has_version(&any_version, "sandboxes", migration_version).await? {
                return Err(StoreError::Malformed(
                    "runtime migration writer floor is missing".into(),
                ));
            }
        }
    }
    for (floor, envelope) in [
        (RuntimeImageOrigin, image_origin_version),
        (ManagedMachineOrigin, machine_origin_version),
    ] {
        verify_image_floor(&any_version, &rows, floor, envelope).await?;
    }
    Ok(())
}

// formal: no decision — Pass the literal version selector to the caller’s indexed witness.
async fn has_version<'a>(
    any_version: &impl Fn(&'static str, Document) -> BoxFuture<'a, Result<bool, StoreError>>,
    collection: &'static str,
    version: i64,
) -> Result<bool, StoreError> {
    any_version(collection, doc! {"document_schema_version": version}).await
}

// formal: core — Distinguish an exact BSON row, malformed row and absent row. | BSON and MongoDB driver | Read the protected Sandbox version only when this floor is absent. Also decided by work_schema::writer_floor::rules::startup_floor. | work_schema::writer_floor::rules::writer_floor_record
async fn verify_image_floor<'a>(
    any_version: &impl Fn(&'static str, Document) -> BoxFuture<'a, Result<bool, StoreError>>,
    rows: &Collection<Document>,
    floor: WriterFloor,
    envelope: i64,
) -> Result<(), StoreError> {
    let id = writer_floor_record(floor).id;
    let row = rows.find_one(doc! {"_id": id}).await.map_err(|_| {
        StoreError::Unavailable("runtime image origin writer floor unavailable".into())
    })?;
    match observe_floor(floor, row) {
        StartupFloor::Accepted => Ok(()),
        StartupFloor::Malformed => Err(StoreError::Malformed(format!("{id} is not recognized"))),
        StartupFloor::CheckProtectedRows => {
            if has_version(any_version, "sandboxes", envelope).await? {
                return Err(StoreError::Malformed(format!("{id} is missing")));
            }
            Ok(())
        }
    }
}

/// Classify one observed floor with the existing exact BSON document comparison.
// formal: core — Distinguish missing evidence from a malformed floor. | BSON Document | Compare the entire observed document before applying the proved startup gate. Also decided by work_schema::writer_floor::rules::writer_floor_record. | work_schema::writer_floor::rules::startup_floor
pub fn observe_floor(floor: WriterFloor, row: Option<Document>) -> StartupFloor {
    startup_floor(row.map(|row| row == floor_document(floor)))
}

/// The original credential-collection sentinel, with BSON Int64 fields.
// formal: core — Build the exact stored floor row. | BSON Document | Render only the proved identity, version, protocol and optional generation. | work_schema::writer_floor::rules::writer_floor_record
pub fn floor_document(floor: WriterFloor) -> Document {
    let record = writer_floor_record(floor);
    let mut document = doc! {
        "_id": record.id,
        "document_schema_version": record.version,
        "protocol": record.protocol,
    };
    if let Some(generation) = record.generation {
        document.insert("generation", generation);
    }
    document
}

// formal: core — Retain the ordinary floor on the caller's transaction. | MongoDB driver | Use the ordinary floor's exact document and read-before-upsert choice. Also decided by work_schema::writer_floor::rules::retention_reads_before_upsert. | work_schema::writer_floor::rules::writer_floor_record
pub async fn retain_rows(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    retain_floor(rows, session, WriterFloor::Ordinary).await
}

// formal: core — Retain the scoped migration floor on the caller's transaction. | MongoDB driver | Use the original separate marker and immediate upsert. Also decided by work_schema::writer_floor::rules::retention_reads_before_upsert. | work_schema::writer_floor::rules::writer_floor_record
pub async fn retain_runtime_migration(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    retain_floor(rows, session, WriterFloor::RuntimeMigration).await
}

// formal: core — Retain the runtime image floor on the caller's transaction. | MongoDB driver | Use the image floor's exact document and read-before-upsert choice. Also decided by work_schema::writer_floor::rules::retention_reads_before_upsert. | work_schema::writer_floor::rules::writer_floor_record
pub async fn retain_runtime_image_origin(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    retain_floor(rows, session, WriterFloor::RuntimeImageOrigin).await
}

// formal: core — Retain the managed Machine floor on the caller's transaction. | MongoDB driver | Use the Machine floor's exact document and read-before-upsert choice. Also decided by work_schema::writer_floor::rules::retention_reads_before_upsert. | work_schema::writer_floor::rules::writer_floor_record
pub async fn retain_managed_machine_origin(
    rows: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    retain_floor(rows, session, WriterFloor::ManagedMachineOrigin).await
}

// formal: core — Retain the floor in one caller session. | MongoDB driver | When the plan requires a read, only absence triggers the exact upsert. Also decided by work_schema::writer_floor::rules::retention_reads_before_upsert. | work_schema::writer_floor::rules::writer_floor_record
async fn retain_floor(
    rows: &Collection<Document>,
    session: &mut ClientSession,
    floor: WriterFloor,
) -> Result<(), mongodb::error::Error> {
    let document = floor_document(floor);
    if retention_reads_before_upsert(floor)
        && rows
            .find_one(document.clone())
            .session(&mut *session)
            .await?
            .is_some()
    {
        return Ok(());
    }
    rows.update_one(document.clone(), doc! {"$setOnInsert":document})
        .upsert(true)
        .session(session)
        .await?;
    Ok(())
}
