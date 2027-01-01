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
    floor_is_kept, known_floor_ids, missing_floor, retention_reads_before_upsert, startup_floor,
    writer_floor_record, MissingFloor, ProtectedRows, ProtectedRowsFound, StartupFloor,
    WriterFloor,
};

/// Verify the four supported floors in startup order using the caller's version index.
// formal: core — Refuse unknown floors, then verify the four supported ones. | BSON and MongoDB driver | Use the caller's indexed witness and keep the order and the texts of every refusal. | work_schema::writer_floor::rules::known_floor_ids
pub async fn verify<'a>(
    database: &'a mongodb::Database,
    renewed_version: i64,
    migration_version: i64,
    image_origin_version: i64,
    machine_origin_version: i64,
    any_version: impl Fn(&'static str, Document) -> BoxFuture<'a, Result<bool, StoreError>>,
) -> Result<(), StoreError> {
    let ids = Vec::from(known_floor_ids());
    if any_version(
        COLLECTION,
        doc! {"document_schema_version":renewed_version,"_id":{"$nin":ids}},
    )
    .await?
    {
        return Err(StoreError::Malformed(
            "credential writer floor is not recognized".into(),
        ));
    }
    for (floor, version) in [
        (WriterFloor::Ordinary, renewed_version),
        (WriterFloor::RuntimeMigration, migration_version),
        (WriterFloor::RuntimeImageOrigin, image_origin_version),
        (WriterFloor::ManagedMachineOrigin, machine_origin_version),
    ] {
        verify_floor(database, floor, version, &any_version).await?;
    }
    Ok(())
}

/// The reported texts of an unread, a malformed and a missing floor.
// formal: core — Name the refusals of one floor. | Text | The two origin floors report their stored id. | work_schema::writer_floor::rules::writer_floor_record
pub fn floor_errors(floor: WriterFloor) -> [String; 3] {
    let id = writer_floor_record(floor).id;
    match floor {
        WriterFloor::Ordinary => [
            "credential writer floor unavailable".into(),
            "credential writer floor is not recognized".into(),
            "retained work writer floor is missing".into(),
        ],
        WriterFloor::RuntimeMigration => [
            "runtime migration writer floor unavailable".into(),
            "runtime migration writer floor is not recognized".into(),
            "runtime migration writer floor is missing".into(),
        ],
        WriterFloor::RuntimeImageOrigin | WriterFloor::ManagedMachineOrigin => [
            "runtime image origin writer floor unavailable".into(),
            format!("{id} is not recognized"),
            format!("{id} is missing"),
        ],
    }
}

// formal: core — Accept the exact floor row, or an absent one without protected rows. | BSON and MongoDB driver | Read protected rows only for an absent floor, one at a time and only while the rule asks for them. Also decided by work_schema::writer_floor::rules::startup_floor, work_schema::writer_floor::rules::writer_floor_record. | work_schema::writer_floor::rules::missing_floor
async fn verify_floor<'a>(
    database: &'a mongodb::Database,
    floor: WriterFloor,
    version: i64,
    any_version: &impl Fn(&'static str, Document) -> BoxFuture<'a, Result<bool, StoreError>>,
) -> Result<(), StoreError> {
    let [unavailable, malformed, missing] = floor_errors(floor);
    let row = database
        .collection::<Document>(COLLECTION)
        .find_one(doc! {"_id":writer_floor_record(floor).id})
        .await
        .map_err(|_| StoreError::Unavailable(unavailable))?;
    match observe_floor(floor, row) {
        StartupFloor::Accepted => return Ok(()),
        StartupFloor::Malformed => return Err(StoreError::Malformed(malformed)),
        StartupFloor::CheckProtectedRows => {}
    }
    // Loss or downgrade of the sentinel cannot make existing protected
    // work or an unresolved issuance look like a never-activated database.
    let mut found = ProtectedRowsFound::default();
    loop {
        match missing_floor(floor, found) {
            MissingFloor::Read(ProtectedRows::CredentialIssuance) => {
                found.credential_issuance = Some(has_issuance(database).await?);
            }
            MissingFloor::Read(ProtectedRows::Sandboxes) => {
                found.sandboxes = Some(has_version(any_version, "sandboxes", version).await?);
            }
            MissingFloor::Read(ProtectedRows::Workspaces) => {
                found.workspaces = Some(has_version(any_version, "workspaces", version).await?);
            }
            MissingFloor::Refused => return Err(StoreError::Malformed(missing)),
            MissingFloor::NeverActivated => return Ok(()),
        }
    }
}

// formal: blocked — Read one credential issuance by the identity index. | MongoDB driver | A failed read is unavailable and never an absent issuance. | startup_refuses_missing_downgraded_or_malformed_retained_floor
async fn has_issuance(database: &mongodb::Database) -> Result<bool, StoreError> {
    let issuance = database
        .collection::<Document>("sandbox_credential_issuance")
        .find_one(doc! {})
        .hint(Hint::Name("_id_".into()))
        .projection(doc! {"_id": 1})
        .max_time(std::time::Duration::from_secs(2))
        .await
        .map_err(|_| StoreError::Unavailable("work writer floor unavailable".into()))?;
    Ok(issuance.is_some())
}

// formal: no decision — Pass the literal version selector to the caller’s indexed witness.
async fn has_version<'a>(
    any_version: &impl Fn(&'static str, Document) -> BoxFuture<'a, Result<bool, StoreError>>,
    collection: &'static str,
    version: i64,
) -> Result<bool, StoreError> {
    any_version(collection, doc! {"document_schema_version": version}).await
}

/// Classify one observed floor with the existing exact BSON document comparison.
// formal: core — Distinguish missing evidence from a malformed floor. | BSON Document | Pass both complete documents and their equality to the rule. Also decided by work_schema::writer_floor::rules::writer_floor_record. | work_schema::writer_floor::rules::startup_floor
pub fn observe_floor(floor: WriterFloor, row: Option<Document>) -> StartupFloor {
    startup_floor(row.as_ref(), &floor_document(floor), PartialEq::eq)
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

// formal: core — Retain the floor in one caller session. | MongoDB driver | When the plan requires a read, only absence triggers the exact upsert. Also decided by work_schema::writer_floor::rules::retention_reads_before_upsert, work_schema::writer_floor::rules::floor_is_kept. | work_schema::writer_floor::rules::writer_floor_record
async fn retain_floor(
    rows: &Collection<Document>,
    session: &mut ClientSession,
    floor: WriterFloor,
) -> Result<(), mongodb::error::Error> {
    let document = floor_document(floor);
    let found = if retention_reads_before_upsert(floor) {
        rows.find_one(document.clone())
            .session(&mut *session)
            .await?
            .is_some()
    } else {
        false
    };
    if floor_is_kept(floor, found) {
        return Ok(());
    }
    rows.update_one(document.clone(), doc! {"$setOnInsert":document})
        .upsert(true)
        .session(session)
        .await?;
    Ok(())
}
