#![cfg(feature = "reporting")]

use cma_usage::{
    allocation_bucket_lease_rules::*, allocation_bucket_publication_store::Progress,
    allocation_bucket_schema_plan::Lane, sandbox_metrics::MetricsError,
};
use mongodb::bson::{self, doc, Bson};

#[test]
fn claim_clock_and_generation_refuse_invalid_driver_values() {
    assert!(matches!(claim_clock(-1), Err(MetricsError::Unavailable)));
    assert_eq!(claim_clock(1_999).unwrap(), 1);
    assert_eq!(claim_clock(2_000).unwrap(), 2);
    assert!(matches!(
        claim_generation(None),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        claim_generation(Some(0)),
        Err(MetricsError::Unavailable)
    ));
    assert_eq!(claim_generation(Some(19)).unwrap(), 19);
}

#[test]
fn claim_and_fence_bind_the_original_keys_clocks_and_lease_values() {
    let claim = allocation_bucket_claim(Lane::Live);
    assert_eq!(claim.key, "allocation-buckets-v1:live");
    assert_eq!(claim.schema, 1);
    assert_eq!(
        (claim.lease_until, claim.next_at),
        ("$lease_until", "$next_at")
    );
    assert_eq!(
        (claim.conjunction, claim.comparison, claim.server_time),
        ("$and", "$lte", "$$NOW")
    );
    assert_eq!((claim.generation_step, claim.lease_ms), (1, 60_000));

    let fence = publication_lease_filter(Lane::Backfill, "original-holder", 7);
    assert_eq!(fence.key, "allocation-buckets-v1:backfill");
    assert_eq!((fence.holder, fence.generation), ("original-holder", 7));
    assert_eq!(
        (fence.comparison, fence.lease_until, fence.server_time),
        ("$gt", "$lease_until", "$$NOW")
    );
}

#[test]
fn publication_keeps_inclusive_page_caps_and_exact_lease_count() {
    assert!(publication_count(4).is_ok());
    assert!(matches!(publication_count(5), Err(MetricsError::Busy)));
    assert!(publication_bytes(4_194_304).is_ok());
    assert!(matches!(
        publication_bytes(publication_add_bytes(4_194_303, 2)),
        Err(MetricsError::Busy)
    ));
    assert!(matches!(
        publication_fence(0),
        Err(MetricsError::Unavailable)
    ));
    assert!(publication_fence(1).is_ok());
    assert!(matches!(
        publication_fence(2),
        Err(MetricsError::Unavailable)
    ));
}

#[test]
fn unknown_commit_and_active_erasure_keep_publication_unavailable() {
    assert!(publication_commit_result(PublicationCommit::Committed).is_ok());
    for other in [
        PublicationCommit::Retry,
        PublicationCommit::Unknown,
        PublicationCommit::Failed,
    ] {
        assert!(matches!(
            publication_commit_result(other),
            Err(MetricsError::Unavailable)
        ));
    }
    assert!(publication_replace(None).unwrap());
    assert!(!publication_replace(Some(Ok(false))).unwrap());
    assert!(matches!(
        publication_replace(Some(Err(MetricsError::Unavailable))),
        Err(MetricsError::Unavailable)
    ));
    let query = allocation_bucket_erasure("bucket-owner");
    assert_eq!(
        (query.owner, query.active_field, query.status_field),
        ("bucket-owner", "active_subject_hash", "status")
    );
    assert_eq!(
        (query.complete_status, query.array_type, query.disjunction),
        ("completed", "array", "$or")
    );
    assert_eq!(
        (
            query.exists_operator,
            query.exists,
            query.inequality_operator,
            query.type_operator
        ),
        ("$exists", true, "$ne", "$type")
    );
    assert!(!publication_owner_allowed(true));
    assert!(publication_owner_allowed(false));
}

#[test]
fn progress_wire_preserves_fields_and_exact_wake_times() {
    let mut progress = Progress {
        day: 86_400,
        cutoff: 86_460,
        after: Some("sandbox-after".into()),
        pass_complete: false,
    };
    assert_eq!(
        bson::serialize_to_bson(&progress).unwrap(),
        Bson::Document(doc! {
            "day": 86_400_i64, "cutoff": 86_460_i64, "after": "sandbox-after", "pass_complete": false,
        }),
    );
    assert_eq!(publication_delay(progress.pass_complete), 1_000);
    progress.pass_complete = true;
    assert_eq!(publication_delay(progress.pass_complete), 60_000);
}
