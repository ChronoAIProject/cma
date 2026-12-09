use super::{failure, RecordError, MIGRATIONS};
use crate::records::RecordClient;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{deserialize_from_document, doc, spec::BinarySubtype, Binary, Document},
    options::{ReadConcern, ValidationAction, ValidationLevel},
    results::CollectionType,
    Collection, Database, IndexModel,
};
use serde::Deserialize;

pub use cmaeg_core::seal::sender_stop::SenderStopStage;
#[path = "mongo_sender_stop_write.rs"]
mod write;
pub use write::{
    AdmittedSenderStop, OriginalSenderStopBarrier, SenderStopEvidence, SenderStopReadGrant,
    SenderStopRecovery, SenderStopWrite, SenderStopWriteError, VerifiedBarrier,
};

pub(super) const COLLECTION: &str = "eg_sender_stop_records";
pub(crate) const MARKER: &str = "sender_stop_records";
pub(super) const RUNTIME_ACTIONS: &[&str] = &["find", "insert", "update", "listIndexes"];
const VERSION: i32 = 1;

pub struct SenderStopRecords(Collection<Document>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SenderStopRecordV1 {
    #[serde(rename = "_id")]
    id: String,
    schema_version: i32,
    pub revision: i64,
    pub stage: SenderStopStage,
    pub sealed_evidence: Binary,
}

impl SenderStopRecords {
    /// Absence is the only supported downgrade to local barriers. A marker
    /// read failure, incompatible version or failed open must fail closed.
    pub async fn open_if_installed(client: &RecordClient) -> Result<Option<Self>, RecordError> {
        let Some(db) = client.database() else {
            return Ok(None);
        };
        if !marker_installed(&db).await.map_err(failure)? {
            return Ok(None);
        }
        Self::open(client).await.map(Some)
    }

    pub async fn open(client: &RecordClient) -> Result<Self, RecordError> {
        let db = client.database().ok_or_else(|| {
            RecordError::Rejected("sender stop records are unsupported by HTTP storage".into())
        })?;
        let invalid = || RecordError::Unavailable("sender stop storage is not ready".into());
        let status = db
            .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
            .await
            .map_err(failure)?;
        cma_service_auth::mongodb_authority::verify_shared_schema(
            &status,
            db.name(),
            &role(db.name(), false),
        )
        .map_err(|_| invalid())?;
        if !marker_installed(&db).await.map_err(failure)?
            || !has_validator(&db, COLLECTION, &validator())
                .await
                .map_err(failure)?
        {
            return Err(invalid());
        }
        let rows = db.collection::<Document>(COLLECTION);
        let indexes = rows
            .list_indexes()
            .await
            .map_err(failure)?
            .try_collect::<Vec<_>>()
            .await
            .map_err(failure)?;
        if !indexes_valid(&indexes) {
            return Err(invalid());
        }
        Ok(Self(rows))
    }

    pub async fn load(&self, key: &str) -> Result<Option<SenderStopRecordV1>, RecordError> {
        if !cmaeg_core::seal::sender_stop::valid_key(key) {
            return Err(RecordError::Malformed("invalid sender stop key".into()));
        }
        let row = self
            .0
            .find_one(doc! {"_id":key})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(failure)?;
        let invalid = || RecordError::Malformed("invalid sender stop record".into());
        row.map(|row| {
            row.get_i64("revision").map_err(|_| invalid())?;
            row.get_i32("schema_version").map_err(|_| invalid())?;
            let row: SenderStopRecordV1 = deserialize_from_document(row).map_err(|_| invalid())?;
            if row.id != key
                || row.schema_version != VERSION
                || row.revision < 1
                || row.sealed_evidence.subtype != BinarySubtype::Generic
                || row.sealed_evidence.bytes.is_empty()
            {
                return Err(invalid());
            }
            Ok(row)
        })
        .transpose()
    }
}

pub fn role(database: &str, migration: bool) -> Document {
    let (name, privileges) = if migration {
        (
            "cma_eg_sender_stop_migrator",
            vec![
                doc! {"resource":{"db":database,"collection":COLLECTION},
                "actions":["createCollection","listIndexes"]},
                doc! {"resource":{"db":database,"collection":MIGRATIONS},
                "actions":["find","insert","update","collMod"]},
            ],
        )
    } else {
        (
            "cma_eg_sender_stop_runtime",
            vec![
                doc! {"resource":{"db":database,"collection":COLLECTION},"actions":RUNTIME_ACTIONS},
                doc! {"resource":{"db":database,"collection":""},"actions":["listCollections"]},
            ],
        )
    };
    doc! {"createRole":name,"roles":[],"privileges":privileges}
}

pub(super) async fn has_validator(
    db: &Database,
    collection: &str,
    validator: &Document,
) -> mongodb::error::Result<bool> {
    let mut catalog = db
        .list_collections()
        .filter(doc! {"name":collection})
        .await?;
    Ok(catalog.try_next().await?.is_some_and(|info| {
        matches!(info.collection_type, CollectionType::Collection)
            && !info.info.read_only
            && info.options.validator.as_ref() == Some(validator)
            && info
                .options
                .validation_level
                .unwrap_or(ValidationLevel::Strict)
                == ValidationLevel::Strict
            && info
                .options
                .validation_action
                .unwrap_or(ValidationAction::Error)
                == ValidationAction::Error
    }))
}

pub(crate) async fn migrate(db: &Database) -> mongodb::error::Result<()> {
    use cma_service_migrations as schema;
    schema::marker_int32(db, MIGRATIONS, MARKER, "version", &[VERSION], VERSION).await?;
    schema::collection(db, COLLECTION, validator(), true).await?;
    schema::exact_indexes(db, COLLECTION, vec![], indexes_valid).await?;
    schema::collection_with_predecessors(
        db,
        MIGRATIONS,
        marker_validator(),
        false,
        vec![super::schema::migration_validator()],
    )
    .await?;
    schema::update(
        db,
        MIGRATIONS,
        doc! {"_id":MARKER},
        doc! {"$set":{"version":VERSION}},
        true,
        false,
    )
    .await
}

pub(super) fn marker_validator() -> Document {
    let mut catalog = super::schema::migration_validator();
    catalog
        .get_array_mut("$or")
        .expect("marker alternatives")
        .push(doc! {"_id":MARKER,"version":VERSION}.into());
    catalog
}

pub(super) async fn marker_installed(db: &Database) -> mongodb::error::Result<bool> {
    let marker = db
        .collection::<Document>(MIGRATIONS)
        .find_one(doc! {"_id":MARKER})
        .read_concern(ReadConcern::majority())
        .await?;
    match marker {
        None => Ok(false),
        Some(row) if row.get_i32("version").ok() == Some(VERSION) => Ok(true),
        Some(_) => Err(mongodb::error::Error::custom(
            "unsupported sender stop marker",
        )),
    }
}

fn indexes_valid(indexes: &[IndexModel]) -> bool {
    matches!(indexes, [index] if index.keys == doc! {"_id":1}
    && index.options.as_ref().is_some_and(|options| {
        options.name.as_deref() == Some("_id_")
            && options.expire_after.is_none()
            && options.partial_filter_expression.is_none()
            && options.sparse != Some(true)
            && options.hidden != Some(true)
            && options.collation.is_none()
    }))
}

fn validator() -> Document {
    doc! {"$jsonSchema":{
        "bsonType":"object", "additionalProperties":false,
        "required":["_id","schema_version","revision","stage","sealed_evidence"],
        "properties":{
            "_id":{"bsonType":"string","pattern":r"\A[0-9a-f]{64}\z"},
            "schema_version":{"bsonType":"int","enum":[VERSION]},
            "revision":{"bsonType":"long","minimum":1},
            "stage":{"enum":["requested","barrier_recorded","receipt_recorded"]},
            "sealed_evidence":{"bsonType":"binData"}
        }
    }}
}

#[cfg(test)]
#[path = "mongo_sender_stop_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mongo_sender_stop_write_tests.rs"]
mod write_tests;
