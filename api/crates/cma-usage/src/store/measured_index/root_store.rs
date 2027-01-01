//! Session-bound generation roots and manifests for the measured custody index.

use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};
use serde::{de::DeserializeOwned, Serialize};

use super::{model, sharded_generation, CaptureError};
use crate::allocated_project_rules::projection_matched;
use crate::measured_index_root_rules::{
    measured_index_legacy_root, measured_index_manifest_read, measured_index_manifest_write,
    measured_index_ready_generation,
    measured_index_root_error, measured_index_root_exists, measured_index_same_epoch,
    measured_index_select_generation, IndexedGenerationRead, IndexedManifestRead,
    IndexedManifestWrite, IndexedStoredRoot,
};

pub enum TransactionError {
    Store(CaptureError),
    Driver(mongodb::error::Error),
}

impl From<CaptureError> for TransactionError {
    // formal: no decision — Lift the supplied custody error verbatim.
    fn from(error: CaptureError) -> Self {
        Self::Store(error)
    }
}

impl From<mongodb::error::Error> for TransactionError {
    // formal: no decision — Lift the supplied MongoDB error verbatim.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

pub type ActiveGeneration =
    IndexedStoredRoot<model::Generation, sharded_generation::ShardedGeneration>;

pub struct RootStore<'a> {
    pub manifests: &'a Collection<Document>,
    pub writer_floor: &'a str,
}

impl RootStore<'_> {
    // formal: core — Return the actual root's generation only after the original Ready gate. | measured_index_root_rules::measured_index_ready_generation
    pub async fn ready_generation(
        &self,
        session: &mut ClientSession,
    ) -> Result<u64, TransactionError> {
        let (generation, phase) = match self.active_generation(session, false).await? {
            ActiveGeneration::Legacy(root) => (root.generation, root.phase),
            ActiveGeneration::Sharded(root) => (root.generation, root.phase),
        };
        measured_index_ready_generation(generation, phase == model::Phase::Ready)
            .ok_or_else(|| CaptureError::Unavailable.into())
    }

    // formal: core — Return only the actual retained legacy root where the caller needs the legacy shape. | measured_index_root_rules::measured_index_legacy_root
    pub async fn root(
        &self,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<model::Generation, TransactionError> {
        measured_index_legacy_root(self.active_generation(session, snapshot).await?)
            .ok_or_else(|| CaptureError::Unavailable.into())
    }

    // formal: core — Select the decoder from the original BSON fields and validate the decoded epoch. | measured_index_root_rules::measured_index_select_generation
    pub async fn active_generation(
        &self,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<ActiveGeneration, TransactionError> {
        let mut action = self.manifests.find_one(doc! {"_id": model::ROOT_ID});
        if snapshot {
            action = action.read_concern(ReadConcern::snapshot());
        }
        let row = action
            .session(session)
            .await?
            .ok_or(CaptureError::Unavailable)?;
        match measured_index_select_generation(
            row.get_i64("generation").ok(),
            row.get_i64("schema_version").ok(),
        ) {
            IndexedGenerationRead::Legacy(generation) => {
                let root: model::Generation = model::open(&row, model::ROOT_ID, generation, None)?;
                root.validate()?;
                self.verify_epoch(generation, root.generation, &root.writer_floor_sha256)?;
                Ok(ActiveGeneration::Legacy(root))
            }
            IndexedGenerationRead::Sharded(generation) => {
                let root: sharded_generation::ShardedGeneration = model::open_versioned(
                    &row,
                    model::ROOT_ID,
                    generation,
                    sharded_generation::VERSION,
                    None,
                )?;
                root.validate()?;
                self.verify_epoch(generation, root.generation, &root.writer_floor_sha256)?;
                Ok(ActiveGeneration::Sharded(root))
            }
            IndexedGenerationRead::Corrupt => Err(CaptureError::Corrupt.into()),
        }
    }

    // formal: core — Verify the actual envelope, decoded generation and both writer floors. | measured_index_root_rules::measured_index_same_epoch
    fn verify_epoch(
        &self,
        envelope: u64,
        payload: u64,
        writer_floor: &str,
    ) -> Result<(), CaptureError> {
        measured_index_same_epoch(envelope, payload, writer_floor, self.writer_floor)
            .then_some(())
            .ok_or(CaptureError::Unavailable)
    }

    // formal: core — Open the real manifest only when its specific digest is expected. | measured_index_root_rules::measured_index_manifest_read
    pub async fn manifest<T: Serialize + DeserializeOwned + Default>(
        &self,
        id: &str,
        generation: u64,
        expected: Option<&str>,
        snapshot: bool,
        session: &mut ClientSession,
    ) -> Result<T, TransactionError> {
        let mut action = self.manifests.find_one(doc! {"_id": id});
        if snapshot {
            action = action.read_concern(ReadConcern::snapshot());
        }
        let row = action.session(session).await?;
        match measured_index_manifest_read(row, expected) {
            IndexedManifestRead::Open { row, digest } => {
                Ok(model::open(&row, id, generation, Some(digest))?)
            }
            IndexedManifestRead::Empty => Ok(T::default()),
            IndexedManifestRead::Corrupt => Err(CaptureError::Corrupt.into()),
        }
    }

    // formal: core — Decode only the original versioned manifest from the requested MongoDB read. | measured_index_model_rules::measured_index_envelope
    pub async fn authority<T: Serialize + DeserializeOwned>(
        &self,
        id: &str,
        generation: u64,
        snapshot: bool,
        session: &mut ClientSession,
    ) -> Result<Option<T>, TransactionError> {
        let mut action = self.manifests.find_one(doc! {"_id": id});
        if snapshot {
            action = action.read_concern(ReadConcern::snapshot());
        }
        action
            .session(session)
            .await?
            .map(|row| model::open_versioned(&row, id, generation, sharded_generation::VERSION, None).map_err(Into::into))
            .transpose()
    }

    // formal: core — Use the original v1 envelope and same-session write plan. | measured_index_root_rules::measured_index_manifest_write
    pub async fn replace_manifest<T: Serialize>(
        &self,
        id: &str,
        generation: u64,
        previous: Option<&str>,
        value: &T,
        session: &mut ClientSession,
    ) -> Result<String, TransactionError> {
        self.write_manifest(id, generation, 1, previous, value, session)
            .await
    }

    // formal: core — Apply the original insert or exact replacement coordinates and use the actual matched count. | measured_index_root_rules::measured_index_manifest_write
    pub async fn write_manifest<T: Serialize>(
        &self,
        id: &str,
        generation: u64,
        version: i64,
        previous: Option<&str>,
        value: &T,
        session: &mut ClientSession,
    ) -> Result<String, TransactionError> {
        let row = model::sealed_versioned(id, generation, version, value)?;
        let digest = model::digest(value)?;
        match measured_index_manifest_write(id, generation, version, previous) {
            IndexedManifestWrite::Replace { id, generation, version, previous } => {
                let result = self.manifests.replace_one(
                    doc! {"_id": id, "generation": model::signed(generation)?, "schema_version": version, "payload_sha256": previous},
                    row,
                ).session(session).await?;
                if !projection_matched(result.matched_count) {
                    return Err(CaptureError::Unavailable.into());
                }
            }
            IndexedManifestWrite::Insert => {
                self.manifests.insert_one(row).session(session).await?;
            }
        }
        Ok(digest)
    }
}

// formal: core — Check presence of the original root without interpreting a failed driver read as absence. | measured_index_root_rules::measured_index_root_exists
pub async fn started(manifests: &Collection<Document>) -> Result<bool, CaptureError> {
    let root = manifests
        .find_one(doc! {"_id": model::ROOT_ID})
        .await
        .map_err(|_| CaptureError::Unavailable)?;
    Ok(measured_index_root_exists(root.as_ref()))
}

// formal: core — Preserve the original custody error or use the original driver-error fallback. | measured_index_root_rules::measured_index_root_error
pub fn store_error(error: TransactionError) -> CaptureError {
    let observed = match error {
        TransactionError::Store(error) => Some(error),
        TransactionError::Driver(_) => None,
    };
    measured_index_root_error(observed, CaptureError::Unavailable)
}
