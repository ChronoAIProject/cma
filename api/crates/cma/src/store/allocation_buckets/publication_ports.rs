//! Connect Usage bucket publication to the application transaction and erasure reads.
use super::{unavailable, DayBucket, Lane, ReportingStore, Result};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use cma_usage::{
    allocation_bucket_lease_rules::{AllocationBucketErasure, PublicationCommit},
    allocation_bucket_publication_store::{
        self as publication, AllocationBucketTransaction, Progress,
    },
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub(super) use cma_usage::allocation_bucket_publication_store::Lease;

pub(super) struct BucketTransaction<'a>(pub(super) &'a ReportingStore);

impl AllocationBucketTransaction for BucketTransaction<'_> {
    // formal: blocked — Start the original MongoDB guarded transaction for the Usage publication_fence rule. | publication_failure_rolls_back_earlier_bucket_and_checkpoint
    async fn start<'a>(&'a self, session: &'a mut ClientSession) -> Result<()> {
        start_transaction(session).await.map_err(unavailable)
    }

    // formal: blocked — Forward the actual MongoDB commit through the tested outcome projection for publication_commit_result. | bucket_commit_projection_preserves_all_driver_outcomes
    async fn commit<'a>(&'a self, session: &'a mut ClientSession) -> PublicationCommit {
        bucket_commit_outcome(commit_transaction(session).await)
    }

    // formal: blocked — Query MongoDB under the publication session with the proved allocation_bucket_erasure fields. | publication_failure_rolls_back_earlier_bucket_and_checkpoint
    async fn active_erasure<'a>(
        &'a self,
        query: AllocationBucketErasure<'a>,
        session: &'a mut ClientSession,
    ) -> Result<bool> {
        let hash =
            layer2_core::account_deletion::subject_hash(&layer2_core::SubjectId::new(query.owner));
        let mut exists = Document::new();
        exists.insert(query.exists_operator, query.exists);
        let mut unequal = Document::new();
        unequal.insert(query.inequality_operator, query.complete_status);
        let mut bson_type = Document::new();
        bson_type.insert(query.type_operator, query.array_type);
        let mut active = Document::new();
        active.insert(query.active_field, exists);
        let mut unfinished = Document::new();
        unfinished.insert(query.status_field, unequal);
        let mut malformed = Document::new();
        malformed.insert(query.status_field, bson_type);
        let mut filter = doc! {"subject_hash": hash};
        filter.insert(query.disjunction, vec![active, unfinished, malformed]);
        Ok(self
            .0
            .collection(crate::store::account_deletions::RECORDS)
            .find_one(filter)
            .projection(doc! {"_id": 1_i32})
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .is_some())
    }
}

// formal: blocked — Project the four MongoDB driver dispositions to the actual publication_commit_result input. | bucket_commit_projection_preserves_all_driver_outcomes
fn bucket_commit_outcome(outcome: CommitOutcome) -> PublicationCommit {
    match outcome {
        CommitOutcome::Committed => PublicationCommit::Committed,
        CommitOutcome::Retry(_) => PublicationCommit::Retry,
        CommitOutcome::Unknown(_) => PublicationCommit::Unknown,
        CommitOutcome::Failed(_) => PublicationCommit::Failed,
    }
}

impl ReportingStore {
    // formal: blocked — Bind the original MongoDB reporting store to Usage's allocation_bucket_claim and claim_generation decisions. | lease_expiry_takeover_and_release_fence_data_and_progress
    pub(super) async fn claim_allocation_buckets(&self, lane: Lane) -> Result<Option<Lease>> {
        publication::claim_allocation_buckets(self, lane).await
    }

    // formal: blocked — Supply the original MongoDB transaction and erasure read to Usage's publication_commit_result rule. | unknown_commit_reconciles_buckets_and_progress_before_retry
    pub(super) async fn publish_allocation_buckets(
        &self,
        lease: &Lease,
        buckets: &[DayBucket],
        progress: &Progress,
    ) -> Result<()> {
        publication::publish_allocation_buckets(
            self,
            &BucketTransaction(self),
            lease,
            buckets,
            progress,
        )
        .await
    }
}

#[cfg(test)]
mod outcome_tests {
    use super::{bucket_commit_outcome, CommitOutcome, PublicationCommit};
    use cma_usage::{
        allocation_bucket_lease_rules::publication_commit_result, sandbox_metrics::MetricsError,
    };
    use mongodb::error::Error;

    #[test]
    fn bucket_commit_projection_preserves_all_driver_outcomes() {
        let success = bucket_commit_outcome(CommitOutcome::Committed);
        let retry = bucket_commit_outcome(CommitOutcome::Retry(Error::custom("confirmed abort")));
        let unknown =
            bucket_commit_outcome(CommitOutcome::Unknown(Error::custom("lost commit reply")));
        let failed =
            bucket_commit_outcome(CommitOutcome::Failed(Error::custom("definite failure")));
        assert!(matches!(success, PublicationCommit::Committed));
        assert!(matches!(retry, PublicationCommit::Retry));
        assert!(matches!(unknown, PublicationCommit::Unknown));
        assert!(matches!(failed, PublicationCommit::Failed));
        assert!(publication_commit_result(success).is_ok());
        for other in [retry, unknown, failed] {
            assert!(matches!(
                publication_commit_result(other),
                Err(MetricsError::Unavailable)
            ));
        }
    }
}
