//! Fixed root membership and versioned keys for partitioned custody.

use super::model::{day_entries_match, Certification, Phase};
#[cfg(test)]
use super::sharded_capacity::SHARDS;
use super::CaptureError;
use crate::measured_index_generation_rules::{
    measured_index_add_shard, measured_index_generation,
    measured_index_shard_key, measured_index_shards_complete, IndexedCertificate,
    IndexedGenerationEvidence, IndexedShardKey, IndexedShardTotals,
};
use crate::measured_index_model_rules::IndexedDirectoryHeader;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VERSION: i64 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShardedGeneration {
    pub generation: u64,
    pub revision: u64,
    pub phase: Phase,
    pub writer_floor_sha256: String,
    pub predecessor_sha256: Option<String>,
    pub cursor: Option<String>,
    pub backfilled_rows: u64,
    pub certification: Option<Certification>,
}

impl ShardedGeneration {
    // formal: core — Validate the original initialized generation before returning it. | measured_index_generation_rules::measured_index_generation
    pub fn new(
        generation: u64,
        writer_floor_sha256: String,
        predecessor_sha256: Option<String>,
    ) -> Result<Self, CaptureError> {
        let value = Self {
            generation,
            revision: 1,
            phase: Phase::Building,
            writer_floor_sha256,
            predecessor_sha256,
            cursor: None,
            backfilled_rows: 0,
            certification: None,
        };
        value.validate()?;
        Ok(value)
    }

    // formal: core — Validate the actual retained generation, predecessor, cursor and certificate. | measured_index_generation_rules::measured_index_generation
    pub fn validate(&self) -> Result<(), CaptureError> {
        let certification = self.certification.as_ref().map(|proof| IndexedCertificate {
            rows: proof.original_rows,
            digest: &proof.ordered_sha256,
        });
        measured_index_generation(IndexedGenerationEvidence {
            generation: self.generation,
            revision: self.revision,
            writer_floor: &self.writer_floor_sha256,
            predecessor: self.predecessor_sha256.as_deref(),
            cursor: self.cursor.as_deref(),
            backfilled: self.backfilled_rows,
            ready: self.phase == Phase::Ready,
            certification,
        })
        .then_some(())
        .ok_or(CaptureError::Corrupt)
    }

    // formal: core — Admit the actual shard identity, seal and rows, and require all slots before returning the original records. | measured_index_generation_rules::measured_index_shards_complete
    pub fn verify_shards(
        &self,
        roots: impl IntoIterator<Item = ShardRoot>,
        sealed: bool,
    ) -> Result<BTreeMap<u8, ShardRoot>, CaptureError> {
        let mut expected = BTreeMap::new();
        let mut totals = IndexedShardTotals {
            members: 0,
            rows: 0,
        };
        for root in roots {
            root.validate(self.generation)?;
            totals = measured_index_add_shard(&totals, root.shard, root.sealed, sealed, root.rows)
                .ok_or(CaptureError::Corrupt)?;
            expected.insert(root.shard, root);
        }
        let certified_rows = self.certification.as_ref().map(|proof| proof.original_rows);
        measured_index_shards_complete(&totals, expected.len(), certified_rows)
            .then_some(expected)
            .ok_or(CaptureError::Corrupt)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShardRoot {
    pub generation: u64,
    pub shard: u8,
    pub revision: u64,
    pub sealed: bool,
    pub rows: u64,
    pub days: BTreeMap<String, String>,
}

impl ShardRoot {
    // formal: core — Validate the original initialized slot and generation before returning the root. | measured_index_generation_rules::measured_index_shard_header
    pub fn new(generation: u64, shard: u8) -> Result<Self, CaptureError> {
        let root = Self {
            generation,
            shard,
            revision: 1,
            sealed: false,
            rows: 0,
            days: BTreeMap::new(),
        };
        root.validate(generation)?;
        Ok(root)
    }

    // formal: core — Bind the actual shard header and every original day entry in the same decision. | measured_index_model_rules::measured_index_directory
    pub fn validate(&self, generation: u64) -> Result<(), CaptureError> {
        let header = IndexedDirectoryHeader::Shard {
            expected_generation: generation,
            generation: self.generation,
            shard: self.shard,
            revision: self.revision,
        };
        day_entries_match(header, &self.days)
            .then_some(())
            .ok_or(CaptureError::Corrupt)
    }
}

// formal: core — Preserve the shard root key from the original generation and slot. | measured_index_generation_rules::measured_index_shard_key
pub fn shard_id(generation: u64, shard: u8) -> String {
    measured_index_shard_key(
        IndexedShardKey::Root,
        &[&generation.to_string(), &shard.to_string()],
    )
}

// formal: core — Preserve the shard day key from the original generation, slot and day. | measured_index_generation_rules::measured_index_shard_key
pub fn day_id(generation: u64, shard: u8, day: u64) -> String {
    measured_index_shard_key(
        IndexedShardKey::Day,
        &[
            &generation.to_string(),
            &shard.to_string(),
            &day.to_string(),
        ],
    )
}

// formal: core — Preserve the shard hour key from the original generation, slot and hour. | measured_index_generation_rules::measured_index_shard_key
pub fn hour_id(generation: u64, shard: u8, hour: u64) -> String {
    measured_index_shard_key(
        IndexedShardKey::Hour,
        &[
            &generation.to_string(),
            &shard.to_string(),
            &hour.to_string(),
        ],
    )
}

// formal: core — Preserve the shard series key including the exact incoming series. | measured_index_generation_rules::measured_index_shard_key
pub fn series_id(generation: u64, shard: u8, hour: u64, series: &str) -> String {
    measured_index_shard_key(
        IndexedShardKey::Series,
        &[
            &generation.to_string(),
            &shard.to_string(),
            &hour.to_string(),
            series,
        ],
    )
}

// formal: core — Preserve the calendar key for the original generation. | measured_index_generation_rules::measured_index_shard_key
pub fn calendar_id(generation: u64) -> String {
    measured_index_shard_key(IndexedShardKey::Calendar, &[&generation.to_string()])
}

// formal: core — Preserve the predecessor key for the original generation. | measured_index_generation_rules::measured_index_shard_key
pub fn predecessor_id(generation: u64) -> String {
    measured_index_shard_key(IndexedShardKey::Predecessor, &[&generation.to_string()])
}

// formal: core — Preserve the permits key for the original generation, hour and series. | measured_index_generation_rules::measured_index_shard_key
pub fn permits_id(generation: u64, hour: u64, series: &str) -> String {
    measured_index_shard_key(
        IndexedShardKey::Permits,
        &[&generation.to_string(), &hour.to_string(), series],
    )
}

// formal: core — Preserve the segment key including the actual permit. | measured_index_generation_rules::measured_index_shard_key
pub fn segment_id(generation: u64, hour: u64, series: &str, permit: u8) -> String {
    measured_index_shard_key(
        IndexedShardKey::Segment,
        &[
            &generation.to_string(),
            &hour.to_string(),
            series,
            &permit.to_string(),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(generation: u64) -> Vec<ShardRoot> {
        (0..SHARDS)
            .map(|shard| ShardRoot::new(generation, shard).unwrap())
            .collect()
    }

    #[test]
    fn all_shards_including_empty_shards_are_part_of_the_generation() {
        let directory = ShardedGeneration::new(2, "a".repeat(64), Some("b".repeat(64))).unwrap();
        let complete = roots(2);
        assert_eq!(
            directory
                .verify_shards(complete.clone(), false)
                .unwrap()
                .len(),
            usize::from(SHARDS)
        );
        for invalid in [
            complete[..63].to_vec(),
            roots(3),
            [complete[..63].to_vec(), vec![complete[0].clone()]].concat(),
        ] {
            assert!(matches!(
                directory.verify_shards(invalid, false),
                Err(CaptureError::Corrupt)
            ));
        }
    }

    #[test]
    fn a_sealing_receipt_requires_every_shard_and_the_certified_row_floor() {
        let mut directory =
            ShardedGeneration::new(2, "a".repeat(64), Some("b".repeat(64))).unwrap();
        directory.phase = Phase::Ready;
        directory.cursor = Some("sample:fixture".into());
        directory.backfilled_rows = 1;
        directory.certification = Some(Certification {
            original_rows: 1,
            ordered_sha256: "b".repeat(64),
        });
        directory.validate().unwrap();
        let mut complete = roots(2);
        for shard in &mut complete {
            shard.sealed = true;
        }
        assert!(matches!(
            directory.verify_shards(complete.clone(), true),
            Err(CaptureError::Corrupt)
        ));
        complete[17].rows = 1;
        assert!(directory.verify_shards(complete.clone(), true).is_ok());
        complete[17].sealed = false;
        assert!(matches!(
            directory.verify_shards(complete, true),
            Err(CaptureError::Corrupt)
        ));
    }

    #[test]
    fn generation_rejects_overflow_and_noncanonical_days() {
        let directory = ShardedGeneration::new(1, "a".repeat(64), None).unwrap();
        let mut complete = roots(1);
        complete[0].rows = u64::MAX;
        complete[1].rows = 1;
        assert!(matches!(
            directory.verify_shards(complete, false),
            Err(CaptureError::Corrupt)
        ));

        let mut root = ShardRoot::new(1, 0).unwrap();
        root.days.insert(u64::MAX.to_string(), "b".repeat(64));
        assert!(root.validate(1).is_ok());
        root.days.insert("01".into(), "b".repeat(64));
        assert!(matches!(root.validate(1), Err(CaptureError::Corrupt)));
    }

    #[test]
    fn stored_shard_keys_keep_their_prefixes_and_coordinate_order() {
        assert_eq!(shard_id(3, 17), "shard:3:17");
        assert_eq!(day_id(3, 17, 23), "shard-day:3:17:23");
        assert_eq!(hour_id(3, 17, 29), "shard-hour:3:17:29");
        assert_eq!(series_id(3, 17, 29, "s:2"), "shard-series:3:17:29:s:2");
        assert_eq!(calendar_id(3), "shard-calendar:3");
        assert_eq!(predecessor_id(3), "shard-predecessor:3");
        assert_eq!(permits_id(3, 29, "s:2"), "permits:3:29:s:2");
        assert_eq!(segment_id(3, 29, "s:2", 7), "permit-segment:3:29:s:2:7");
    }
}
