use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::{hold_at, io, BARRIER, MANIFEST};
use crate::config::RuntimeConfig;
use crate::failure::Result;

use cma_runtime::ledger_descriptor::{
    conversion_intent, descriptor_application_matches, descriptor_database_version_matches,
    descriptor_generation_at_least_birth, descriptor_identity_matches, descriptor_path_matches,
    descriptor_predecessor, descriptor_store_spelling_matches, descriptor_version,
    exact_intent_encoding, historical_fresh_intent, historical_generation_matches,
    sealed_fresh_intent, DescriptorIdentity,
};
pub(super) use cma_runtime::ledger_descriptor::{LEGACY_VERSION, LIVE_VERSION};

pub(super) struct FreshIntent {
    pub(super) target: Descriptor,
    database_sha256: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedFreshIntent<T> {
    version: u8,
    target: T,
    database_sha256: String,
}

impl FreshIntent {
    pub(super) fn sealed(target: Descriptor, database_sha256: String) -> Self {
        Self {
            target,
            database_sha256: Some(database_sha256),
        }
    }

    // formal: blocked — Decode a retained fresh intent before checking its exact canonical bytes. | Serde and filesystem | sealed_fresh_intent, historical_fresh_intent and exact_intent_encoding own the observed decisions.
    pub(super) fn read(config: &RuntimeConfig) -> Result<Self> {
        let bytes = io::read(&config.state_root.join(super::publication::INTENT))?;
        let intent = match serde_json::from_slice::<SealedFreshIntent<Descriptor>>(&bytes) {
            Ok(sealed) => {
                Descriptor::decode(config, &sealed.target.bytes()?)?;
                if !sealed_fresh_intent(
                    sealed.version,
                    sealed.target.version,
                    sealed
                        .target
                        .predecessor
                        .as_ref()
                        .map(|source| source.generation),
                    &sealed.database_sha256,
                ) {
                    return Err(hold_at("publication.intent_version"));
                }
                Self::sealed(sealed.target, sealed.database_sha256)
            }
            Err(_) => {
                // The pre-cutover publisher wrote the canonical descriptor itself.
                let target = Descriptor::decode(config, &bytes)?;
                if !historical_fresh_intent(target.version) {
                    return Err(hold_at("publication.intent_version"));
                }
                Self {
                    target,
                    database_sha256: None,
                }
            }
        };
        if !exact_intent_encoding(&bytes, &intent.bytes()?) {
            return Err(hold_at("publication.intent_encoding"));
        }
        Ok(intent)
    }

    pub(super) fn database_sha256(&self) -> Option<&str> {
        self.database_sha256.as_deref()
    }

    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        match &self.database_sha256 {
            Some(digest) => serde_json::to_vec(&SealedFreshIntent {
                version: 1,
                target: &self.target,
                database_sha256: digest.clone(),
            })
            .map_err(|_| hold_at("publication.intent_encode")),
            None => self.target.bytes(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Predecessor {
    pub(super) generation: u64,
    pub(super) database_sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConversionIntent {
    pub(super) version: u8,
    pub(super) target: Descriptor,
    pub(super) target_sha256: String,
}

impl ConversionIntent {
    // formal: blocked — Read a conversion intent and require its original binding and canonical bytes. | Serde and filesystem | conversion_intent and exact_intent_encoding own the pure decisions.
    pub(super) fn read(config: &RuntimeConfig) -> Result<Self> {
        let bytes = io::read(
            &config
                .state_root
                .join(super::publication::CONVERSION_INTENT),
        )?;
        let intent: Self =
            serde_json::from_slice(&bytes).map_err(|_| hold_at("conversion.intent_decode"))?;
        Descriptor::decode(config, &intent.target.bytes()?)?;
        if !conversion_intent(
            intent.version,
            intent
                .target
                .predecessor
                .as_ref()
                .map(|source| source.generation),
            &intent.target_sha256,
        ) || !exact_intent_encoding(&bytes, &intent.bytes()?)
        {
            return Err(hold_at("conversion.intent_version"));
        }
        Ok(intent)
    }

    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| hold_at("conversion.intent_encode"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Descriptor {
    pub(super) version: u8,
    pub(super) store: String,
    pub(super) sandbox: String,
    pub(super) home: String,
    pub(super) state_root: PathBuf,
    pub(super) home_root: PathBuf,
    pub(super) transfer_root: PathBuf,
    pub(super) born: u64,
    pub(super) admission: String,
    pub(super) pages: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) predecessor: Option<Predecessor>,
}

impl Descriptor {
    pub(super) fn new(config: &RuntimeConfig, store: String) -> Result<Self> {
        Ok(Self {
            version: LIVE_VERSION,
            store,
            sandbox: config.sandbox_id.clone(),
            home: config
                .home_identity
                .clone()
                .ok_or_else(|| hold_at("descriptor.home_identity"))?,
            state_root: config.state_root.clone(),
            home_root: config.home.clone(),
            transfer_root: config.checkpoint_root.clone(),
            born: config.generation,
            admission: "fresh".into(),
            pages: super::PAGES,
            predecessor: None,
        })
    }
    pub(super) fn load(config: &RuntimeConfig) -> Result<Self> {
        Self::decode(config, &io::read(&config.state_root.join(MANIFEST))?)
    }
    // formal: blocked — Decode and bind a retained descriptor to its original configured identity. | Serde, UUID and std::path components | descriptor_version, descriptor_predecessor, descriptor_identity_matches, descriptor_path_matches and descriptor_store_spelling_matches check the pure admission.
    pub(super) fn decode(config: &RuntimeConfig, bytes: &[u8]) -> Result<Self> {
        let descriptor: Self =
            serde_json::from_slice(bytes).map_err(|_| hold_at("descriptor.decode"))?;
        let expected = Self::new(config, descriptor.store.clone())?;
        if !descriptor_version(descriptor.version) {
            return Err(hold_at("descriptor.version"));
        }
        if let Some(source) = &descriptor.predecessor {
            if !descriptor_predecessor(
                descriptor.version,
                descriptor.born,
                config.generation,
                source.generation,
                &source.database_sha256,
            ) {
                return Err(hold_at("descriptor.predecessor"));
            }
        }
        if !descriptor_identity_matches(
            DescriptorIdentity {
                sandbox: &descriptor.sandbox,
                home: &descriptor.home,
                admission: &descriptor.admission,
                pages: descriptor.pages,
            },
            DescriptorIdentity {
                sandbox: &expected.sandbox,
                home: &expected.home,
                admission: &expected.admission,
                pages: expected.pages,
            },
            descriptor.born,
            config.generation,
        ) || !descriptor_path_matches(
            &crate::paths::path_parts(&descriptor.state_root),
            &crate::paths::path_parts(&expected.state_root),
        ) || !descriptor_path_matches(
            &crate::paths::path_parts(&descriptor.home_root),
            &crate::paths::path_parts(&expected.home_root),
        ) || !descriptor_path_matches(
            &crate::paths::path_parts(&descriptor.transfer_root),
            &crate::paths::path_parts(&expected.transfer_root),
        ) {
            return Err(hold_at("descriptor.identity"));
        }
        let rendered_store = uuid::Uuid::parse_str(&descriptor.store)
            .ok()
            .map(|id| id.to_string());
        if !descriptor_store_spelling_matches(&descriptor.store, rendered_store.as_deref()) {
            return Err(hold_at("descriptor.identity"));
        }
        Ok(descriptor)
    }
    pub(super) fn historical(&self) -> Self {
        let mut historical = self.clone();
        historical.version = LEGACY_VERSION;
        historical.predecessor = None;
        historical
    }
    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| hold_at("descriptor.encode"))
    }

    pub(super) fn verify_historical_fresh(&self, db: &rusqlite::Connection) -> Result<()> {
        if !historical_fresh_intent(self.version)
            || !historical_generation_matches(self.database_generation(db)?, self.born)
        {
            return Err(hold_at("publication.historical_generation"));
        }
        // Fingerprint the exact locked historical schema, including constraints,
        // indexes and any extra triggers. This reader never initializes it.
        const SCHEMA: &str = "891380e99f4c693476399b7b12b753c66ecd78a536208b5850a1df9e8fa873da";
        let mut digest = Sha256::new();
        digest.update(b"chrono.runtime.mutation-ledger.schema.v2\0");
        let mut query = db
            .prepare(
                "SELECT type,name,tbl_name,sql FROM sqlite_schema
             WHERE name NOT GLOB 'sqlite_*' ORDER BY name LIMIT 10",
            )
            .map_err(|_| hold_at("publication.historical_schema"))?;
        let mut rows = query
            .query([])
            .map_err(|_| hold_at("publication.historical_schema"))?;
        while let Some(row) = rows
            .next()
            .map_err(|_| hold_at("publication.historical_schema"))?
        {
            for index in 0..4 {
                let value = row
                    .get_ref(index)
                    .map_err(|_| hold_at("publication.historical_schema"))?;
                let field = value
                    .as_str()
                    .map_err(|_| hold_at("publication.historical_schema"))?;
                if field.len() > 65_536 {
                    return Err(hold_at("publication.historical_schema"));
                }
                digest.update((field.len() as u64).to_be_bytes());
                digest.update(field.as_bytes());
            }
        }
        if format!("{:x}", digest.finalize()) != SCHEMA {
            return Err(hold_at("publication.historical_schema"));
        }
        let unused: bool = db.query_row(
            "SELECT count(*)=1 AND coalesce(min(singleton=1 AND revision=0 AND reserved=0 AND operations=0 AND authority=0 AND terminal=0),0)
             AND NOT EXISTS(SELECT 1 FROM authority) AND NOT EXISTS(SELECT 1 FROM scope_budget)
             AND NOT EXISTS(SELECT 1 FROM cleanup_budget) AND NOT EXISTS(SELECT 1 FROM operations)
             AND NOT EXISTS(SELECT 1 FROM logical_processes) FROM accounting",
            [],
            |row| row.get(0),
        ).map_err(|_| hold_at("publication.historical_unused"))?;
        if !unused {
            return Err(hold_at("publication.historical_unused"));
        }
        Ok(())
    }

    pub(super) fn database_generation(&self, database: &rusqlite::Connection) -> Result<u64> {
        let pragma = |name| {
            database
                .pragma_query_value(None, name, |row| row.get::<_, i64>(0))
                .map_err(|_| hold_at("descriptor.database_version"))
        };
        if !descriptor_application_matches(pragma("application_id")?)
            || !descriptor_database_version_matches(pragma("user_version")?, self.version)
        {
            return Err(hold_at("descriptor.database_version"));
        }
        let store = uuid::Uuid::parse_str(&self.store).map_err(|_| hold_at("descriptor.store"))?;
        let generation: Vec<u8> = database
            .query_row(
                "SELECT generation FROM metadata WHERE singleton=1 AND sandbox=?1 AND home=?2
                   AND state_root=?3 AND home_root=?4 AND transfer_root=?5 AND store_id=?6
                   AND admission=?7 AND (SELECT count(*) FROM metadata)=1",
                rusqlite::params![
                    self.sandbox,
                    self.home,
                    self.state_root
                        .to_str()
                        .ok_or_else(|| hold_at("descriptor.path"))?,
                    self.home_root
                        .to_str()
                        .ok_or_else(|| hold_at("descriptor.path"))?,
                    self.transfer_root
                        .to_str()
                        .ok_or_else(|| hold_at("descriptor.path"))?,
                    store.as_bytes().as_slice(),
                    self.admission,
                ],
                |row| row.get(0),
            )
            .map_err(|_| hold_at("descriptor.database_metadata"))?;
        let generation = generation
            .try_into()
            .map(u64::from_be_bytes)
            .map_err(|_| hold_at("descriptor.database_generation"))?;
        if !descriptor_generation_at_least_birth(generation, self.born) {
            return Err(hold_at("descriptor.database_generation"));
        }
        Ok(generation)
    }
    pub(super) fn install(&self) -> PathBuf {
        self.transfer_root.join("runtime-state").join(BARRIER)
    }
    pub(super) fn markers(&self, generation: u64) -> Vec<PathBuf> {
        ["mutation-authority", "runtime-mutations"]
            .into_iter()
            .map(|name| {
                self.state_root
                    .join(format!("process-generation-{generation}"))
                    .join(name)
                    .join(BARRIER)
            })
            .collect()
    }
    pub(super) fn base_markers(&self) -> Vec<PathBuf> {
        let mut paths = vec![self.install()];
        paths.extend(
            ["mutation-authority", "runtime-mutations"]
                .map(|name| self.state_root.join(name).join(BARRIER)),
        );
        paths.extend(self.markers(self.born));
        paths
    }
    pub(super) fn verify(&self, paths: impl IntoIterator<Item = PathBuf>) -> Result<()> {
        let bytes = self.bytes()?;
        let historical = self
            .predecessor
            .as_ref()
            .map(|source| {
                let mut paths = self.base_markers();
                paths.extend(self.markers(source.generation));
                self.historical().bytes().map(|bytes| (paths, bytes))
            })
            .transpose()?;
        for path in paths {
            let expected = historical
                .as_ref()
                .filter(|(paths, _)| paths.contains(&path))
                .map_or(bytes.as_slice(), |(_, bytes)| bytes.as_slice());
            if io::read(&path)? != expected {
                return Err(hold_at("descriptor.barrier_content"));
            }
            if path != self.install() {
                let mut entries = std::fs::read_dir(
                    path.parent()
                        .ok_or_else(|| hold_at("descriptor.barrier_parent"))?,
                )
                .map_err(|_| hold_at("descriptor.barrier_inventory"))?;
                let entry = entries
                    .next()
                    .ok_or_else(|| hold_at("descriptor.barrier_missing"))?
                    .map_err(|_| hold_at("descriptor.barrier_entry"))?;
                if entry.file_name() != BARRIER || entries.next().is_some() {
                    return Err(hold_at("descriptor.barrier_directory"));
                }
            }
        }
        Ok(())
    }
    pub(super) fn publish(&self, paths: impl IntoIterator<Item = PathBuf>) -> Result<()> {
        for (index, path) in paths.into_iter().enumerate() {
            let _ = index;
            self.publish_marker(&path)?;
            #[cfg(test)]
            super::tests::checkpoint(&self.state_root, &format!("barrier-{index}"))?;
        }
        Ok(())
    }

    pub(super) fn publish_marker(&self, path: &std::path::Path) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| hold_at("descriptor.barrier_parent"))?;
        if !io::empty(parent)? {
            return Err(hold_at("descriptor.publication_empty"));
        }
        io::make_directory(parent)?;
        io::create(path, &self.bytes()?)
    }
}
