use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::{hold_at, io, MANIFEST};
use crate::config::RuntimeConfig;
use crate::failure::Result;

use cma_runtime::ledger_descriptor::{
    barrier_contents, barrier_entry_matches, barrier_inventory_matches, barrier_publication,
    conversion_intent, descriptor_application_matches, descriptor_database_version_matches,
    descriptor_generation_bytes, descriptor_identity_matches, descriptor_install_parts,
    descriptor_marker_parts, descriptor_path_matches, descriptor_predecessor,
    descriptor_store_spelling_matches, descriptor_version, exact_intent_encoding, fresh_descriptor,
    fresh_intent_encoding, historical_descriptor_header, historical_fresh_intent,
    historical_generation_matches, historical_schema_digest_matches, historical_schema_field_fits,
    sealed_fresh_intent, unused_historical_ledger, DescriptorIdentity, HistoricalAccounting,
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

    // formal: core — Apply checked sealed and historical admission before the canonical encoding check over the original bytes. | ledger_descriptor::exact_intent_encoding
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

    // formal: no decision — Borrow the optional digest from the original intent.
    pub(super) fn database_sha256(&self) -> Option<&str> {
        self.database_sha256.as_deref()
    }

    // formal: core — Encode the selected format and original target through Serde. | ledger_descriptor::fresh_intent_encoding
    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        match fresh_intent_encoding(self.database_sha256()) {
            Some(encoding) => serde_json::to_vec(&SealedFreshIntent {
                version: encoding.version,
                target: &self.target,
                database_sha256: encoding.digest.to_owned(),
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
    // formal: core — Check the original decoded conversion binding before comparing the canonical bytes. | ledger_descriptor::conversion_intent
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

    // formal: no decision — Serialize the original intent and format the Serde failure.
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
    // formal: core — Project RuntimeConfig and retain the original owned store. | ledger_descriptor::fresh_descriptor
    pub(super) fn new(config: &RuntimeConfig, store: String) -> Result<Self> {
        let descriptor = fresh_descriptor(
            store,
            &config.sandbox_id,
            config.home_identity.as_deref(),
            (&config.state_root, &config.home, &config.checkpoint_root),
            config.generation,
        )
        .ok_or_else(|| hold_at("descriptor.home_identity"))?;
        Ok(Self {
            version: descriptor.version,
            store: descriptor.store,
            sandbox: descriptor.sandbox.to_owned(),
            home: descriptor.home.to_owned(),
            state_root: descriptor.state_root.clone(),
            home_root: descriptor.home_root.clone(),
            transfer_root: descriptor.transfer_root.clone(),
            born: descriptor.born,
            admission: descriptor.admission.into(),
            pages: descriptor.pages,
            predecessor: descriptor.predecessor,
        })
    }
    // formal: core — Read the retained manifest and delegate to the descriptor decoder. | ledger_descriptor::descriptor_identity_matches
    pub(super) fn load(config: &RuntimeConfig) -> Result<Self> {
        Self::decode(config, &io::read(&config.state_root.join(MANIFEST))?)
    }
    // formal: core — Bind observed Serde fields, UUID spelling and native paths after version and predecessor admission. | ledger_descriptor::descriptor_identity_matches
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
    // formal: core — Replace the checked historical header and retain the remaining descriptor fields. | ledger_descriptor::historical_descriptor_header
    pub(super) fn historical(&self) -> Self {
        let (version, predecessor) = historical_descriptor_header();
        Self {
            version,
            predecessor,
            ..self.clone()
        }
    }
    // formal: no decision — Serialize the original descriptor and format the Serde failure.
    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| hold_at("descriptor.encode"))
    }

    // formal: core — Observe SQLite schema and accounting, then apply the historical generation and schema checks before qualifying custody. | ledger_descriptor::unused_historical_ledger
    pub(super) fn verify_historical_fresh(&self, db: &rusqlite::Connection) -> Result<()> {
        if !historical_fresh_intent(self.version)
            || !historical_generation_matches(self.database_generation(db)?, self.born)
        {
            return Err(hold_at("publication.historical_generation"));
        }
        // Fingerprint the exact locked historical schema, including constraints,
        // indexes and any extra triggers. This reader never initializes it.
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
                if !historical_schema_field_fits(field) {
                    return Err(hold_at("publication.historical_schema"));
                }
                digest.update((field.len() as u64).to_be_bytes());
                digest.update(field.as_bytes());
            }
        }
        if !historical_schema_digest_matches(format!("{:x}", digest.finalize()).as_bytes()) {
            return Err(hold_at("publication.historical_schema"));
        }
        // The matched STRICT schema has six non-null INTEGER fields. With
        // exactly one row, each minimum supplies that row's original field.
        let (accounting, effect_tables) = db
            .query_row(
                "SELECT count(*), min(singleton), min(revision), min(reserved),
                        min(operations), min(authority), min(terminal),
                        EXISTS(SELECT 1 FROM authority), EXISTS(SELECT 1 FROM scope_budget),
                        EXISTS(SELECT 1 FROM cleanup_budget), EXISTS(SELECT 1 FROM operations),
                        EXISTS(SELECT 1 FROM logical_processes) FROM accounting",
                [],
                |row| {
                    Ok((
                        HistoricalAccounting {
                            rows: row.get(0)?,
                            singleton: row.get(1)?,
                            revision: row.get(2)?,
                            reserved: row.get(3)?,
                            operations: row.get(4)?,
                            authority: row.get(5)?,
                            terminal: row.get(6)?,
                        },
                        [
                            row.get(7)?,
                            row.get(8)?,
                            row.get(9)?,
                            row.get(10)?,
                            row.get(11)?,
                        ],
                    ))
                },
            )
            .map_err(|_| hold_at("publication.historical_unused"))?;
        if !unused_historical_ledger(accounting, effect_tables) {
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
        descriptor_generation_bytes(&generation, self.born)
            .ok_or_else(|| hold_at("descriptor.database_generation"))
    }
    // formal: core — Join the checked installation components under the original transfer root. | ledger_descriptor::descriptor_install_parts
    pub(super) fn install(&self) -> PathBuf {
        let (directory, marker) = descriptor_install_parts();
        self.transfer_root.join(directory).join(marker)
    }
    // formal: core — Render the observed generation and join the checked marker components in their original order. | ledger_descriptor::descriptor_marker_parts
    pub(super) fn markers(&self, generation: u64) -> Vec<PathBuf> {
        let (generation, directories, marker) = descriptor_marker_parts(generation);
        directories
            .into_iter()
            .map(|name| {
                self.state_root
                    .join(format!("process-generation-{generation}"))
                    .join(name)
                    .join(marker)
            })
            .collect()
    }
    // formal: core — Apply the marker plan to installation, the base state and the original birth generation in order. | ledger_descriptor::descriptor_marker_parts
    pub(super) fn base_markers(&self) -> Vec<PathBuf> {
        let (_, directories, marker) = descriptor_marker_parts(self.born);
        let mut paths = vec![self.install()];
        paths.extend(directories.map(|name| self.state_root.join(name).join(marker)));
        paths.extend(self.markers(self.born));
        paths
    }
    // formal: core — Select the required bytes for each observed path and check its filesystem inventory through the exact marker rules. | ledger_descriptor::barrier_contents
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
        let historical_parts = historical.as_ref().map(|(paths, _)| {
            paths
                .iter()
                .map(|path| crate::paths::path_parts(path))
                .collect::<Vec<_>>()
        });
        let historical_views = historical_parts
            .as_ref()
            .map(|paths| paths.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let (historical_paths, historical_bytes) = historical_views
            .as_deref()
            .zip(historical.as_ref().map(|(_, bytes)| bytes.as_slice()))
            .unwrap_or((&[], &bytes));
        let install = self.install();
        let install_parts = crate::paths::path_parts(&install);
        for path in paths {
            let observed = crate::paths::path_parts(&path);
            let expected = barrier_contents(&observed, historical_paths, historical_bytes, &bytes);
            if !exact_intent_encoding(&io::read(&path)?, expected) {
                return Err(hold_at("descriptor.barrier_content"));
            }
            if !descriptor_path_matches(&observed, &install_parts) {
                let mut entries = std::fs::read_dir(
                    path.parent()
                        .ok_or_else(|| hold_at("descriptor.barrier_parent"))?,
                )
                .map_err(|_| hold_at("descriptor.barrier_inventory"))?;
                let entry = entries
                    .next()
                    .ok_or_else(|| hold_at("descriptor.barrier_missing"))?
                    .map_err(|_| hold_at("descriptor.barrier_entry"))?;
                if !barrier_entry_matches(entry.file_name().as_encoded_bytes())
                    || !barrier_inventory_matches(entries.next().is_some())
                {
                    return Err(hold_at("descriptor.barrier_directory"));
                }
            }
        }
        Ok(())
    }
    // formal: core — Execute the checked marker publication in the caller's supplied order. | ledger_descriptor::barrier_publication
    pub(super) fn publish(&self, paths: impl IntoIterator<Item = PathBuf>) -> Result<()> {
        for (index, path) in paths.into_iter().enumerate() {
            let _ = index;
            self.publish_marker(&path)?;
            #[cfg(test)]
            super::tests::checkpoint(&self.state_root, &format!("barrier-{index}"))?;
        }
        Ok(())
    }

    // formal: core — Observe and execute the exact checked directory and marker plan through std::fs. | ledger_descriptor::barrier_publication
    pub(super) fn publish_marker(&self, path: &std::path::Path) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| hold_at("descriptor.barrier_parent"))?;
        let (directory, marker) = barrier_publication(parent, path, io::empty(parent)?)
            .ok_or_else(|| hold_at("descriptor.publication_empty"))?;
        io::make_directory(directory)?;
        io::create(marker, &self.bytes()?)
    }
}
