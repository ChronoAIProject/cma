//! Capacity accounting for a series split across independent custody manifests.

use super::model::{MAX_DAYS, MAX_SERIES_HOUR_ROWS};
use super::CaptureError;
pub use crate::measured_index_capacity_rules::IndexedPermit as Permit;
use crate::measured_index_capacity_rules::{
    measured_index_day_admission, measured_index_day_count, measured_index_days_match,
    measured_index_first_permit, measured_index_partition, measured_index_register_permit,
    measured_index_segment_bit, measured_index_select_permit, measured_index_usage_matches,
    IndexedDayAdmission,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const SHARDS: u8 = u64::BITS as u8;
const ROWS_PER_SEGMENT: usize = MAX_SERIES_HOUR_ROWS / SHARDS as usize;
const _: () = assert!(MAX_SERIES_HOUR_ROWS == ROWS_PER_SEGMENT * SHARDS as usize);

pub struct SamplePartition {
    pub preferred: u8,
    pub fallback: u8,
}

impl SamplePartition {
    // formal: core — Partition the two actual SHA-256 digest bytes using the original slot count. | measured_index_capacity_rules::measured_index_partition
    pub fn for_sample(physical_sample_id: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"cma-measured-custody-shard-v2\0");
        hasher.update(physical_sample_id.as_bytes());
        let bytes = hasher.finalize();
        let (preferred, fallback) = measured_index_partition(bytes[0], bytes[1]);
        Self {
            preferred,
            fallback,
        }
    }
}

/// A segment is free to initialize only while its bit has never been set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermitDirectory {
    registered: u64,
}

impl PermitDirectory {
    // formal: core — Register exactly the chosen unset bit and keep every prior permit. | measured_index_capacity_rules::measured_index_register_permit
    pub fn register(&mut self, segment: u8) -> Result<(), CaptureError> {
        self.registered = measured_index_register_permit(self.registered, segment)
            .ok_or(CaptureError::Corrupt)?;
        Ok(())
    }

    // formal: core — Decide from the original bit set and the actual decoded segment count. | measured_index_capacity_rules::measured_index_select_permit
    pub fn selected(
        &self,
        segment: u8,
        used: Option<usize>,
    ) -> Result<Option<Permit>, CaptureError> {
        measured_index_select_permit(self.registered, segment, used, ROWS_PER_SEGMENT)
            .map_err(|()| CaptureError::Corrupt)
    }

    /// A full decision requires the complete set of initialized segments.
    // formal: core — Search the original circular slot order using the actual verified usage. | measured_index_capacity_rules::measured_index_first_permit
    pub fn alternative(
        &self,
        offset: u8,
        usage: &BTreeMap<u8, usize>,
    ) -> Result<Option<Permit>, CaptureError> {
        measured_index_segment_bit(offset).ok_or(CaptureError::Corrupt)?;
        self.verify_usage(usage)?;
        let counts: [Option<usize>; SHARDS as usize] =
            std::array::from_fn(|slot| usage.get(&(slot as u8)).copied());
        measured_index_first_permit(self.registered, offset, &counts, ROWS_PER_SEGMENT)
            .map_err(|()| CaptureError::Corrupt)
    }

    // formal: core — Validate all original decoded counts and their exact permit cardinality. | measured_index_capacity_rules::measured_index_usage_matches
    pub fn verify_usage(&self, usage: &BTreeMap<u8, usize>) -> Result<(), CaptureError> {
        let counts: Vec<_> = usage
            .iter()
            .take(usize::from(SHARDS) + 1)
            .map(|(&segment, &used)| (segment, used))
            .collect();
        measured_index_usage_matches(
            self.registered,
            &counts,
            ROWS_PER_SEGMENT,
        )
        .then_some(())
        .ok_or(CaptureError::Corrupt)
    }
}

/// Register each calendar day once, regardless of how many shards have its rows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayDirectory {
    days: BTreeSet<u64>,
}

impl DayDirectory {
    // formal: core — Require the actual day directory to fit the existing calendar bound. | measured_index_capacity_rules::measured_index_day_count
    pub fn validate(&self) -> Result<(), CaptureError> {
        measured_index_day_count(self.days.len(), MAX_DAYS)
            .then_some(())
            .ok_or(CaptureError::Corrupt)
    }

    // formal: core — Register the actual absent day only when the existing directory has room. | measured_index_capacity_rules::measured_index_day_admission
    pub fn register(&mut self, day: u64) -> Result<bool, CaptureError> {
        match measured_index_day_admission(self.days.len(), MAX_DAYS, self.days.contains(&day)) {
            IndexedDayAdmission::Invalid => Err(CaptureError::Corrupt),
            IndexedDayAdmission::Retained => Ok(false),
            IndexedDayAdmission::Full => Err(CaptureError::Unavailable),
            IndexedDayAdmission::Register => Ok(self.days.insert(day)),
        }
    }

    // formal: core — Compare both exact sorted day sets after the original directory bound. | measured_index_capacity_rules::measured_index_days_match
    pub fn verify_days(&self, observed: &BTreeSet<u64>) -> Result<(), CaptureError> {
        let expected: Vec<_> = self.days.iter().take(MAX_DAYS + 1).copied().collect();
        let observed: Vec<_> = observed.iter().take(MAX_DAYS + 1).copied().collect();
        measured_index_days_match(&expected, &observed, MAX_DAYS)
            .then_some(())
            .ok_or(CaptureError::Corrupt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_identity_determines_both_partitions() {
        let first = SamplePartition::for_sample("first");
        let repeated = SamplePartition::for_sample("first");
        assert_eq!(first.preferred, repeated.preferred);
        assert_eq!(first.fallback, repeated.fallback);
        let discovered: BTreeSet<_> = (0..1024)
            .map(|i| SamplePartition::for_sample(&format!("sample-{i}")).preferred)
            .collect();
        assert_eq!(discovered, (0..SHARDS).collect());
    }

    #[test]
    fn a_missing_registered_segment_cannot_be_spent_or_reinitialized() {
        let mut directory = PermitDirectory::default();
        assert_eq!(
            directory.selected(7, None).unwrap(),
            Some(Permit::Register(7))
        );
        directory.register(7).unwrap();
        assert!(matches!(
            directory.selected(7, None),
            Err(CaptureError::Corrupt)
        ));
        assert!(matches!(directory.register(7), Err(CaptureError::Corrupt)));
        assert!(matches!(
            directory.alternative(4, &BTreeMap::new()),
            Err(CaptureError::Corrupt)
        ));
        assert_eq!(
            directory.selected(7, Some(3)).unwrap(),
            Some(Permit::Spend {
                segment: 7,
                used: 3
            })
        );
    }

    #[test]
    fn fallback_can_use_any_unspent_permit_before_declaring_the_series_full() {
        let mut directory = PermitDirectory::default();
        let mut usage = BTreeMap::new();
        for segment in 0..SHARDS {
            directory.register(segment).unwrap();
            usage.insert(segment, ROWS_PER_SEGMENT);
        }
        assert_eq!(usage.values().sum::<usize>(), MAX_SERIES_HOUR_ROWS);
        assert_eq!(directory.alternative(32, &usage).unwrap(), None);
        usage.insert(31, ROWS_PER_SEGMENT - 1);
        assert_eq!(
            directory.alternative(32, &usage).unwrap(),
            Some(Permit::Spend {
                segment: 31,
                used: ROWS_PER_SEGMENT - 1
            })
        );
        usage.remove(&19);
        assert!(matches!(
            directory.alternative(32, &usage),
            Err(CaptureError::Corrupt)
        ));
        usage.insert(64, ROWS_PER_SEGMENT);
        assert!(matches!(
            directory.alternative(32, &usage),
            Err(CaptureError::Corrupt)
        ));
    }

    #[test]
    fn each_day_consumes_the_shared_limit_once() {
        let mut directory = DayDirectory::default();
        for day in 0..MAX_DAYS as u64 {
            assert!(directory.register(day).unwrap());
            assert!(!directory.register(day).unwrap());
        }
        assert!(matches!(
            directory.register(MAX_DAYS as u64),
            Err(CaptureError::Unavailable)
        ));
        assert!(!directory.register(0).unwrap());
    }
}
