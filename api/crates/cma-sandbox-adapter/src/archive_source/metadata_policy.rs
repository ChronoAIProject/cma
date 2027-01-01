use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("metadata_policy_spec.rs");

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SourceMetadata {
    pub device: u64,
    pub inode: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub length: u64,
    pub links: u64,
    pub modified_seconds: i64,
    pub modified_nanos: i64,
    pub changed_seconds: i64,
    pub changed_nanos: i64,
}
// Preserve the named archive record and field order at the Serde boundary.
#[derive(Serialize, Deserialize)]
#[serde(rename = "SourceMetadata", deny_unknown_fields)]
struct SourceMetadataCodec {
    device: u64,
    inode: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    length: u64,
    links: u64,
    modified_seconds: i64,
    modified_nanos: i64,
    changed_seconds: i64,
    changed_nanos: i64,
}

impl Serialize for SourceMetadata {
    // formal: no decision — Carry each field of the named record to Serde unchanged.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SourceMetadataCodec {
            device: self.device,
            inode: self.inode,
            mode: self.mode,
            uid: self.uid,
            gid: self.gid,
            length: self.length,
            links: self.links,
            modified_seconds: self.modified_seconds,
            modified_nanos: self.modified_nanos,
            changed_seconds: self.changed_seconds,
            changed_nanos: self.changed_nanos,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SourceMetadata {
    // formal: no decision — Forward decoder failure or carry each decoded field unchanged.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let record = SourceMetadataCodec::deserialize(deserializer)?;
        Ok(Self {
            device: record.device,
            inode: record.inode,
            mode: record.mode,
            uid: record.uid,
            gid: record.gid,
            length: record.length,
            links: record.links,
            modified_seconds: record.modified_seconds,
            modified_nanos: record.modified_nanos,
            changed_seconds: record.changed_seconds,
            changed_nanos: record.changed_nanos,
        })
    }
}

// Rule — All recorded metadata fields must match the observed file or directory.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures archive_metadata_rule(expected, observed, matches)))]
pub fn archive_metadata_matches(expected: &SourceMetadata, observed: &SourceMetadata) -> bool {
    expected.device == observed.device
        && expected.inode == observed.inode
        && expected.mode == observed.mode
        && expected.uid == observed.uid
        && expected.gid == observed.gid
        && expected.length == observed.length
        && expected.links == observed.links
        && expected.modified_seconds == observed.modified_seconds
        && expected.modified_nanos == observed.modified_nanos
        && expected.changed_seconds == observed.changed_seconds
        && expected.changed_nanos == observed.changed_nanos
}
