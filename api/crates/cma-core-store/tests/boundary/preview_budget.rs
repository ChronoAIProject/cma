use cma_core_store::agent_log_segments::{
    preview_budget::{
        catalog_response, PreviewBudget, PreviewRows, MAX_SOURCE_BYTES, READ_DEADLINE,
    },
    read_observation::{ReadObservation, ReadPort},
    TransactionLogError,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    options::ClientOptions,
    Client, ClientSession, Database, SessionCursor,
};
use std::future::{ready, Future, IntoFuture};

struct UnusedReadPort;

impl ReadObservation for UnusedReadPort {
    fn document(&mut self, _: usize) {}
    fn complete(&mut self) {}

    fn next_in_session<'a>(
        &'a mut self,
        _: &'a mut SessionCursor<RawDocumentBuf>,
        _: &'a mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<Option<RawDocumentBuf>>> + Send + 'a {
        ready(Ok(None))
    }
}

impl ReadPort for UnusedReadPort {
    type Observation = Self;
    const SOURCE_KEY_INDEX: &'static str = "test_index";

    fn find(_: &str) -> Self::Observation {
        Self
    }

    fn evidence_lag(_: &'static str, _: i64, _: i64) {}

    fn read_agent(_: &Document) -> Result<Agent, SandboxStoreError> {
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    }

    fn measure_segmented_point<F>(read: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send,
    {
        read.into_future()
    }

    fn inspect_source_key_index(
        _: &Database,
    ) -> impl Future<Output = Result<Vec<Document>, &'static str>> + Send {
        ready(Ok(Vec::new()))
    }
}

#[tokio::test(start_paused = true)]
async fn preview_charge_and_deadline_keep_exact_edges() {
    assert_eq!(MAX_SOURCE_BYTES, 8 * 1024 * 1024);
    assert_eq!(READ_DEADLINE, std::time::Duration::from_secs(2));
    let mut budget = PreviewBudget::<UnusedReadPort>::new();
    assert_eq!(
        budget.projection().unwrap(),
        doc! {"_id":0,"preview_size":{"$bsonSize":"$$ROOT"},"preview_row":{"$cond":[{"$lte":[{"$bsonSize":"$$ROOT"},8_388_480_i64]},"$$ROOT",null]}}
    );
    assert!(budget
        .require_bytes((MAX_SOURCE_BYTES - 128) as i64)
        .is_ok());
    assert!(budget
        .require_bytes((MAX_SOURCE_BYTES - 127) as i64)
        .is_err());
    assert!(budget.require_bytes(-1).is_err());

    assert!(budget.charge(MAX_SOURCE_BYTES - 128).is_ok());
    assert_eq!((budget.reads, budget.bytes), (1, MAX_SOURCE_BYTES - 128));
    assert!(budget.require_bytes(0).is_ok());
    assert!(budget.require_bytes(1).is_err());

    tokio::time::advance(READ_DEADLINE - std::time::Duration::from_nanos(1)).await;
    assert!(budget.check().is_ok());
    tokio::time::advance(std::time::Duration::from_nanos(1)).await;
    assert!(matches!(
        budget.check(),
        Err(TransactionLogError::Domain(
            SandboxStoreError::AgentLogCapacityExceeded
        ))
    ));

    let mut budget = PreviewBudget::<UnusedReadPort>::new();
    assert!(budget.charge(MAX_SOURCE_BYTES + 1).is_err());
    assert_eq!((budget.reads, budget.bytes), (1, MAX_SOURCE_BYTES + 1));
    assert!(budget.check().is_ok());
    assert!(budget.charge(MAX_SOURCE_BYTES - 127).is_err());
    assert_eq!(budget.reads, 2);
    assert!(budget.check().is_err());
    let mut budget = PreviewBudget::<UnusedReadPort>::new();
    assert!(budget.charge_document(&doc! {}).is_ok());
    assert_eq!((budget.reads, budget.bytes), (1, 5));
}

#[tokio::test(start_paused = true)]
async fn preview_keeps_raw_and_catalog_charges_before_refusal() {
    let row = doc! {};
    let make_raw = |envelope: Document| {
        RawDocumentBuf::from_bytes(mongodb::bson::serialize_to_vec(&envelope).unwrap()).unwrap()
    };
    let mut budget = PreviewBudget::<UnusedReadPort>::new();
    let exact = make_raw(doc! { "preview_size": 5_i32, "preview_row": row.clone() });
    let raw_len = exact.as_bytes().len();
    assert_eq!(budget.unpack(exact).unwrap().as_bytes(), &[5, 0, 0, 0, 0]);
    assert_eq!((budget.reads, budget.bytes), (1, raw_len));

    let wrong = make_raw(doc! { "preview_size": 6_i64, "preview_row": row.clone() });
    let wrong_len = wrong.as_bytes().len();
    assert!(matches!(
        budget.unpack(wrong),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!((budget.reads, budget.bytes), (2, raw_len + wrong_len));

    let mut budget = PreviewBudget::<UnusedReadPort>::new();
    budget.charge(MAX_SOURCE_BYTES - 128).unwrap();
    let mut successful_responses = 0;
    let result = budget
        .catalog(async {
            for _ in 0..26 {
                if catalog_response(&row).is_ok() {
                    successful_responses += 1;
                }
            }
        })
        .await;
    assert_eq!(successful_responses, 25);
    assert!(matches!(
        result,
        Err(TransactionLogError::Domain(
            SandboxStoreError::AgentLogCapacityExceeded
        ))
    ));
    assert_eq!((budget.reads, budget.bytes), (2, MAX_SOURCE_BYTES + 2));
}

#[tokio::test]
async fn an_unanswered_preview_read_charges_nothing() {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(std::time::Duration::from_millis(20));
    let database = Client::with_options(options).unwrap().database("cma");
    let mut session = database.client().start_session().await.unwrap();
    let rows = database.collection::<Document>("rows");
    let row = || doc! {"_id": "row"};
    let mut budget = PreviewBudget::<UnusedReadPort>::new();
    let driver = |failed: Option<TransactionLogError>| {
        assert!(matches!(failed, Some(TransactionLogError::Driver(_))));
    };
    driver(
        budget
            .document(&rows, row(), None, &mut session)
            .await
            .err(),
    );
    driver(
        budget
            .raw_at_offset(&rows, row(), None, 1, &mut session)
            .await
            .err(),
    );
    driver(
        budget
            .preceding_log_row(&rows, row(), &mut session)
            .await
            .err(),
    );
    let mut scan = PreviewRows::new(rows.clone(), row(), 1);
    driver(scan.next(&mut session, &mut budget).await.err());
    assert_eq!((budget.reads, budget.bytes), (0, 0));
    let mut finished = PreviewRows::new(rows, row(), 0);
    assert!(matches!(
        finished.next(&mut session, &mut budget).await,
        Ok(None)
    ));
}
