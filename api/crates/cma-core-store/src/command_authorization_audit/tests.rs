use super::*;

#[tokio::test]
async fn audit_page_validates_first_and_passes_the_original_filter_and_budget() {
    use std::cell::RefCell;

    let calls = RefCell::new(Vec::new());
    let command = AgentCommandId("cmd_fixture".into());
    for limit in [0, 200] {
        let request = PageRequest {
            limit,
            cursor: Some("last-id".into()),
        };
        let result = read_page(&command, &request, 1, |filter, limit| {
            calls.borrow_mut().push((filter, limit));
            async { Ok(Vec::new()) }
        })
        .await;
        if limit == 0 {
            assert!(matches!(result, Err(CommandLedgerError::Invalid)));
        } else {
            assert!(result.unwrap().items.is_empty());
        }
    }
    assert_eq!(
        calls.into_inner(),
        [(
            doc! { "command_id": "cmd_fixture", "_id": { "$gt": "last-id" } },
            201
        )]
    );
}
