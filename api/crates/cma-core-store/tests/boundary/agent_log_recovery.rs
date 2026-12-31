use std::{collections::VecDeque, sync::Mutex};

use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::TransactionLogError,
    agent_log_storage::recovery::{exact_recovery_head, RecoveryLogRead},
};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentId,
    sandbox::{AgentLogEntry, AgentLogKind},
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    Client, ClientSession,
};

#[derive(Default)]
struct Script {
    rows: VecDeque<Option<RawDocumentBuf>>,
    reads: Vec<(Document, bool, Document)>,
}

#[derive(Default)]
struct Reader(Mutex<Script>);

impl Reader {
    fn supply(&self, rows: impl IntoIterator<Item = Option<RawDocumentBuf>>) {
        self.0.lock().unwrap().rows.extend(rows);
    }

    fn reads(&self) -> Vec<(Document, bool, Document)> {
        let mut script = self.0.lock().unwrap();
        assert!(script.rows.is_empty());
        std::mem::take(&mut script.reads)
    }
}

impl RecoveryLogRead for Reader {
    fn recovery_log_point<'a>(
        &'a self,
        filter: Document,
        id_only: bool,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<RawDocumentBuf>, TransactionLogError>> {
        Box::pin(async move {
            let mut script = self.0.lock().unwrap();
            script.reads.push((filter, id_only, session.id().clone()));
            Ok(script.rows.pop_front().expect("unexpected legacy read"))
        })
    }
}

fn log_row(agent: &str, seq: u64) -> RawDocumentBuf {
    let document = log_document(&AgentLogEntry {
        agent_id: AgentId(agent.into()),
        seq,
        appended_at: "2026-09-05T00:00:00Z".into(),
        kind: AgentLogKind::Deleted,
    })
    .unwrap();
    RawDocumentBuf::try_from(document).unwrap()
}

#[tokio::test]
async fn terminal_recovery_preserves_the_read_order_and_filters() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    let session_id = session.id().clone();
    let agent = AgentId("agt_fixture".into());
    let aggregate = doc! {};
    let reader = Reader::default();

    assert!(!exact_recovery_head(
        &reader,
        &agent,
        7,
        &doc! { "agent_log_integrity_quarantine_v1": true },
        &mut session
    )
    .await
    .unwrap());
    assert!(reader.reads().is_empty());

    reader.supply([None]);
    assert!(
        exact_recovery_head(&reader, &agent, 0, &aggregate, &mut session)
            .await
            .unwrap()
    );
    assert_eq!(
        reader.reads(),
        [(doc! {"agent_id": "agt_fixture"}, true, session_id.clone())]
    );

    let tail = doc! {"_id": "agt_fixture:00000000000000000007"};
    let successor = doc! {"agent_id": "agt_fixture", "seq": {"$gt": 7_i64}};
    for (row, expected) in [(None, true), (Some(log_row("agt_fixture", 8)), false)] {
        reader.supply([Some(log_row("agt_fixture", 7)), row]);
        assert_eq!(
            exact_recovery_head(&reader, &agent, 7, &aggregate, &mut session)
                .await
                .unwrap(),
            expected
        );
        assert_eq!(
            reader.reads(),
            [
                (tail.clone(), false, session_id.clone()),
                (successor.clone(), true, session_id.clone()),
            ]
        );
    }

    let mut quarantined = Document::try_from(&log_row("agt_fixture", 7)).unwrap();
    quarantined.insert("agent_log_integrity_quarantine_v1", true);
    for invalid in [
        None,
        Some(log_row("agt_other", 7)),
        Some(log_row("agt_fixture", 6)),
        Some(RawDocumentBuf::try_from(doc! {}).unwrap()),
        Some(RawDocumentBuf::try_from(quarantined).unwrap()),
    ] {
        reader.supply([invalid]);
        assert!(
            !exact_recovery_head(&reader, &agent, 7, &aggregate, &mut session)
                .await
                .unwrap()
        );
        assert_eq!(reader.reads(), [(tail.clone(), false, session_id.clone())]);
    }
}
