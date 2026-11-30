use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::{hold_at, io, BARRIER, MANIFEST};
use crate::config::RuntimeConfig;
use crate::failure::Result;

pub(super) const LEGACY_VERSION: u8 = 2;
pub(super) const LIVE_VERSION: u8 = 4;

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
    pub(super) fn read(config: &RuntimeConfig) -> Result<Self> {
        let bytes = io::read(
            &config
                .state_root
                .join(super::publication::CONVERSION_INTENT),
        )?;
        let intent: Self =
            serde_json::from_slice(&bytes).map_err(|_| hold_at("conversion.intent_decode"))?;
        Descriptor::decode(config, &intent.target.bytes()?)?;
        if intent.version != 1
            || intent.target.predecessor.is_none()
            || !layer3_adapter::runtime_ledger_maintenance::valid_sha256(&intent.target_sha256)
            || intent.bytes()? != bytes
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
    pub(super) fn decode(config: &RuntimeConfig, bytes: &[u8]) -> Result<Self> {
        let descriptor: Self =
            serde_json::from_slice(bytes).map_err(|_| hold_at("descriptor.decode"))?;
        let mut expected = Self::new(config, descriptor.store.clone())?;
        if !matches!(descriptor.version, LEGACY_VERSION | LIVE_VERSION) {
            return Err(hold_at("descriptor.version"));
        }
        expected.version = descriptor.version;
        expected.born = descriptor.born;
        if let Some(source) = &descriptor.predecessor {
            if descriptor.version != LIVE_VERSION
                || !(descriptor.born..=config.generation).contains(&source.generation)
                || !layer3_adapter::runtime_ledger_maintenance::valid_sha256(
                    &source.database_sha256,
                )
            {
                return Err(hold_at("descriptor.predecessor"));
            }
            expected.predecessor = Some(source.clone());
        }
        if descriptor != expected
            || descriptor.born == 0
            || descriptor.born > config.generation
            || uuid::Uuid::parse_str(&descriptor.store).is_err()
            || uuid::Uuid::parse_str(&descriptor.store)
                .map(|id| id.to_string())
                .ok()
                .as_deref()
                != Some(&descriptor.store)
        {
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

    pub(super) fn database_generation(&self, database: &rusqlite::Connection) -> Result<u64> {
        let pragma = |name| {
            database
                .pragma_query_value(None, name, |row| row.get::<_, i64>(0))
                .map_err(|_| hold_at("descriptor.database_version"))
        };
        if pragma("application_id")? != 0x434d4132
            || pragma("user_version")? != i64::from(self.version)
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
        if generation < self.born {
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
