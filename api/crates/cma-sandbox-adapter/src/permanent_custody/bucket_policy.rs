#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bucket_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CustodyBucketObservation<'a> {
    pub name: &'a str,
    pub operation: &'a str,
    pub default_hold: Option<bool>,
    pub uniform_access: Option<bool>,
    pub prevention: &'a str,
    pub encryption_key_present: bool,
    pub lifecycle_rules: Option<Option<usize>>,
    pub metageneration: u64,
}

// Cloud Storage Buckets resource: https://cloud.google.com/storage/docs/json_api/v1/buckets
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_bucket_rule(observation, bucket, operation, result)))]
pub fn custody_bucket_allowed(
    observation: CustodyBucketObservation<'_>,
    bucket: &str,
    operation: &str,
) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("enforced");
    }
    observation.name == bucket
        && observation.operation == operation
        && observation.default_hold == Some(true)
        && observation.uniform_access == Some(true)
        && observation.prevention == "enforced"
        && !observation.encryption_key_present
        && matches!(observation.lifecycle_rules, None | Some(Some(0)))
        && observation.metageneration != 0
}

// Google Cloud Storage bucket naming limits and edge rules: https://cloud.google.com/storage/docs/buckets#naming
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MIN_BUCKET_NAME_BYTES: usize = 3;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_BUCKET_NAME_BYTES: usize = 63;

/// Custody uses lowercase ASCII letters, digits and interior hyphens.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures custody_bucket_name_rule(name@, valid)))]
pub fn custody_bucket_name_valid(name: &[u8]) -> bool {
    name.len() >= MIN_BUCKET_NAME_BYTES
        && name.len() <= MAX_BUCKET_NAME_BYTES
        && name[0] != b'-'
        && name[name.len() - 1] != b'-'
        && name.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool =>
                ensures valid == custody_bucket_name_byte(*byte)
            ))]
            |byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-',
        )
}
