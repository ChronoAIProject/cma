use super::*;

const DOCUMENT_SCHEMA_VERSION: i64 = 1;

fn row() -> Document {
    doc! { "_id": "agt_hint", "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    "status": "working", "record": { "conversation": {
        "last_seq": 18_i64, "runtime_generation": 2_i64, "active_turn": 7_i64
    } } }
}

#[tokio::test]
async fn head_scan_validates_before_querying_and_keeps_cursor_order() {
    use std::cell::RefCell;

    let calls = RefCell::new(Vec::new());
    let mut requested = Vec::new();
    for count in [0, 51, 50] {
        requested.resize_with(count, || AgentId("agt_hint".into()));
        let recorder = &calls;
        let result = read_with(&requested, DOCUMENT_SCHEMA_VERSION, |ids| {
            recorder.borrow_mut().push(("find", ids.len()));
            async move {
                let mut malformed = row();
                malformed.remove("_id");
                let mut second = row();
                second.insert("_id", "agt_second");
                let source = [row(), malformed, second];
                Ok(futures_util::stream::iter(
                    source
                        .into_iter()
                        .enumerate()
                        .map(move |(index, document)| {
                            recorder.borrow_mut().push(("row", index));
                            Ok(document)
                        }),
                ))
            }
        })
        .await;
        match count {
            0 => assert!(result.unwrap().is_empty()),
            51 => assert_eq!(
                result.unwrap_err().code(),
                CommandLedgerError::Invalid.code()
            ),
            50 => {
                let ids: Vec<_> = result
                    .unwrap()
                    .into_iter()
                    .map(|head| head.agent_id.0)
                    .collect();
                assert_eq!(ids, ["agt_hint", "agt_second"]);
            }
            _ => unreachable!(),
        }
    }
    assert_eq!(
        calls.into_inner(),
        [("find", 50), ("row", 0), ("row", 1), ("row", 2)]
    );
}

#[tokio::test]
async fn head_scan_discards_partial_results_on_cursor_failure() {
    let result = read_with(&[AgentId("agt_hint".into())], 1, |_| async {
        Ok(futures_util::stream::iter([
            Ok(row()),
            Err(Error::custom("synthetic cursor failure")),
        ]))
    })
    .await;
    assert_eq!(
        result.unwrap_err().code(),
        CommandLedgerError::Unavailable.code()
    );

    let failure = read_with::<futures_util::stream::Empty<Result<Document, Error>>, _>(
        &[AgentId("agt_hint".into())],
        1,
        |_| async { Err(Error::custom("synthetic find failure")) },
    )
    .await;
    assert_eq!(
        failure.unwrap_err().code(),
        CommandLedgerError::Unavailable.code()
    );
}
