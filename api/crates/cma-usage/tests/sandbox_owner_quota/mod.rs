#[cfg(feature = "reporting")]
use cma_platform::platform_service::SandboxQuotaOverride;
use cma_platform::platform_service::MAX_OWNER_QUOTA_REVISION;
#[cfg(feature = "reporting")]
use cma_types::StoreError;
#[cfg(feature = "reporting")]
use cma_usage::sandbox_owner_quota::decode;
use cma_usage::sandbox_owner_quota_rules::*;
#[cfg(feature = "reporting")]
use mongodb::bson::{doc, Bson};

#[cfg(feature = "reporting")]
#[test]
fn sandbox_quotas_accept_legacy_fences_and_preserve_zero_and_clear() {
    for row in [None, Some(doc! { "fence": 123_i64 })] {
        assert_eq!(
            decode(row.as_ref()).unwrap(),
            SandboxQuotaOverride::default()
        );
    }
    for limit in [Some(0_u16), Some(u16::MAX), None] {
        let row = doc! { "owner_quota": { "revision": 5_i64, "limit": limit.map(i32::from) } };
        assert_eq!(
            decode(Some(&row)).unwrap(),
            SandboxQuotaOverride { revision: 5, limit }
        );
    }
}

#[cfg(feature = "reporting")]
#[test]
fn sandbox_quotas_refuse_corrupt_or_unknown_values_instead_of_using_defaults() {
    for quota in [
        Bson::Null,
        Bson::Document(doc! {"revision": 1_i64}),
        Bson::Document(doc! {"revision": 0_i64, "limit": 0}),
        Bson::Document(doc! {"revision": 1_i64, "limit": -1}),
        Bson::Document(doc! {"revision": 1_i64, "limit": 65536}),
        Bson::Document(doc! {"revision": 1_i64, "limit": "0"}),
        Bson::Document(doc! {"revision": 1_i64, "limit": 0, "unknown": true}),
    ] {
        assert!(matches!(
            decode(Some(&doc! {"owner_quota": quota})),
            Err(StoreError::Malformed(_))
        ));
    }
}

#[test]
fn quota_writes_keep_conflict_precedence_and_the_first_fence() {
    assert!(matches!(
        sandbox_owner_quota_write(7, MAX_OWNER_QUOTA_REVISION),
        OwnerQuotaWrite::Conflict { actual: 7 }
    ));
    assert!(matches!(
        sandbox_owner_quota_write(MAX_OWNER_QUOTA_REVISION, MAX_OWNER_QUOTA_REVISION),
        OwnerQuotaWrite::Exhausted
    ));
    assert!(matches!(
        sandbox_owner_quota_write(0, 0),
        OwnerQuotaWrite::First { revision: 1 }
    ));
    assert!(matches!(
        sandbox_owner_quota_write(1, 1),
        OwnerQuotaWrite::Existing {
            old_revision: 1,
            revision: 2
        }
    ));
}

#[test]
fn public_cohort_is_only_read_for_a_configured_limit() {
    assert!(!sandbox_owner_quota_read_cohort(None));
    assert!(sandbox_owner_quota_read_cohort(Some(2)));
}

#[test]
fn only_a_public_owner_receives_the_configured_limit() {
    assert_eq!(sandbox_owner_quota_public_limit(Some(2), false), None);
    assert_eq!(sandbox_owner_quota_public_limit(Some(2), true), Some(2));
    assert_eq!(sandbox_owner_quota_public_limit(None, true), None);
}

#[test]
fn quota_acknowledgement_requires_one_match_or_an_upsert() {
    use cma_usage::measured_ledger_rules::measured_ledger_interval_claim;

    assert!(!measured_ledger_interval_claim(0, false));
    assert!(measured_ledger_interval_claim(1, false));
    assert!(!measured_ledger_interval_claim(2, false));
    assert!(measured_ledger_interval_claim(0, true));
}
