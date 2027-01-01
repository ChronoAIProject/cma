use std::{collections::VecDeque, sync::Mutex, time::Duration};

use bson::{doc, Document};
use cma_sandbox_ops::{
    outbox_pool_claim_diagnostic::{
        pending_claim_diagnostics, PoolClaimDiagnostic, PoolClaimDiagnosticPort,
        PoolClaimDiagnosticQuery,
    },
    outbox_stored_fields::StoredFieldError,
};
use cma_types::{CompensationDebtKind, DeterministicKeyTree};

#[derive(Default)]
struct Recorder {
    leases: VecDeque<Document>,
    guards: VecDeque<Document>,
    queries: Mutex<Vec<(&'static str, PoolClaimDiagnosticQuery)>>,
}

#[async_trait::async_trait]
impl PoolClaimDiagnosticPort for Recorder {
    type Error = StoredFieldError;
    type Cursor = VecDeque<Document>;

    fn stored_field_error(&self, error: StoredFieldError) -> StoredFieldError {
        error
    }

    async fn leases(&self, query: PoolClaimDiagnosticQuery) -> Result<Self::Cursor, Self::Error> {
        self.queries.lock().unwrap().push(("leases", query));
        Ok(self.leases.clone())
    }

    async fn guards(&self, query: PoolClaimDiagnosticQuery) -> Result<Self::Cursor, Self::Error> {
        self.queries.lock().unwrap().push(("guards", query));
        Ok(self.guards.clone())
    }

    async fn next(&self, cursor: &mut Self::Cursor) -> Result<Option<Document>, Self::Error> {
        Ok(cursor.pop_front())
    }
}

#[tokio::test]
async fn diagnostic_reads_exact_pool_and_skips_empty_guard_query() {
    let empty = Recorder::default();
    assert!(pending_claim_diagnostics(&empty, "pool")
        .await
        .unwrap()
        .is_empty());
    let queries = empty.queries.into_inner().unwrap();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0].0, "leases");
    assert_eq!(queries[0].1.filter, doc! {"pool_id": "pool"});
    assert_eq!(
        queries[0].1.projection,
        doc! {"_id": 1, "sandbox_id": 1, "op_id": 1, "op_fence": 1}
    );
    assert_eq!(queries[0].1.limit, 8);
    assert_eq!(queries[0].1.max_time, Duration::from_millis(500));

    let known = DeterministicKeyTree::new("sandbox", "known", 1);
    let foreign = DeterministicKeyTree::new("sandbox", "foreign", 2);
    let missing = DeterministicKeyTree::new("sandbox", "missing", 3);
    let malformed = DeterministicKeyTree::new("sandbox", "malformed", 0);
    let kind = CompensationDebtKind::PoolClaimCleanup;
    let known = known.compensation_debt_key(kind);
    let foreign = foreign.compensation_debt_key(kind);
    let missing = missing.compensation_debt_key(kind);
    let malformed = malformed.compensation_debt_key(kind);
    let recorder = Recorder {
        leases: [
            doc! {"_id": "lease-a", "sandbox_id": "sandbox", "op_id": "known", "op_fence": 1_i64},
            doc! {"_id": "lease-b", "sandbox_id": "sandbox", "op_id": "foreign", "op_fence": 2_i64},
            doc! {"_id": "lease-c", "sandbox_id": "sandbox", "op_id": "missing", "op_fence": 3_i64},
            doc! {"_id": "lease-d", "sandbox_id": "sandbox", "op_id": "malformed", "op_fence": 0_i32},
        ].into(),
        guards: [
            doc! {"_id": &foreign, "payload": {"claim_key": "foreign", "is_prepared_refill": true}, "status": "pending", "last_error": "authority_mismatch"},
            doc! {"_id": &known, "payload": {"claim_key": "lease-a", "is_prepared_refill": true}, "status": "dead_letter", "last_error": "authority_mismatch"},
            doc! {"_id": &malformed, "payload": {"claim_key": "lease-d", "is_prepared_refill": "malformed"}, "status": "foreign_status", "last_error": "foreign_error"},
        ].into(),
        ..Recorder::default()
    };
    assert_eq!(
        pending_claim_diagnostics(&recorder, "pool").await.unwrap(),
        [
            PoolClaimDiagnostic {
                guard_id: known.clone(),
                origin_operation_kind: "prepared_refill",
                cleanup_outcome: "dead_letter",
                cleanup_error: Some("authority_mismatch")
            },
            PoolClaimDiagnostic {
                guard_id: foreign.clone(),
                origin_operation_kind: "unknown",
                cleanup_outcome: "guard_mismatch",
                cleanup_error: None
            },
            PoolClaimDiagnostic {
                guard_id: missing.clone(),
                origin_operation_kind: "unknown",
                cleanup_outcome: "guard_missing",
                cleanup_error: None
            },
            PoolClaimDiagnostic {
                guard_id: malformed.clone(),
                origin_operation_kind: "unknown",
                cleanup_outcome: "unknown",
                cleanup_error: None
            },
        ]
    );
    let queries = recorder.queries.into_inner().unwrap();
    assert_eq!([queries[0].0, queries[1].0], ["leases", "guards"]);
    assert_eq!(queries.len(), 2);
    assert_eq!(
        queries[1].1.filter,
        doc! {"_id": {"$in": [known, foreign, missing, malformed]}, "kind": "pool_claim_cleanup", "payload.pool_id": "pool"}
    );
    assert_eq!(
        queries[1].1.projection,
        doc! {"_id": 1, "payload.claim_key": 1, "payload.is_prepared_refill": 1, "status": 1, "last_error": 1}
    );
    assert_eq!(queries[1].1.limit, 8);
    assert_eq!(queries[1].1.max_time, Duration::from_millis(500));
}
