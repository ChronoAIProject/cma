use cma_core_store::published_response_settlement::{read_with, rules::*};
use layer2_core::ids::AgentCommandId;
use mongodb::bson::doc;

#[tokio::test]
async fn reads_only_the_origin_and_settles_only_the_eligible_source() {
    let mut calls = Vec::new();
    let row = read_with(
        &mut calls,
        |calls| async move {
            calls.push("start");
            Ok::<_, &str>((calls, Some(doc! {"origin": "cmd"})))
        },
        |row| {
            Ok(Some(AgentCommandId(
                row.get_str("origin").unwrap().to_owned(),
            )))
        },
        |calls, id: AgentCommandId| async move {
            calls.push("command");
            assert_eq!(id.as_str(), "cmd");
            Ok(Some(doc! {"_id": id.as_str()}))
        },
    )
    .await
    .unwrap();
    assert_eq!(calls, ["start", "command"]);
    assert_eq!(row, Some(doc! {"_id": "cmd"}));
    assert_eq!(
        followup::<(), _>(Evidence::Source(Some((true, 7)))),
        Followup::Settle(7)
    );
    assert_eq!(
        followup::<(), _>(Evidence::Source(Some((false, 7)))),
        Followup::None
    );
    assert_eq!(followup::<(), u64>(Evidence::Source(None)), Followup::None);
}

#[tokio::test]
async fn missing_origin_or_decode_error_stops_before_the_command_read() {
    let mut calls = Vec::new();
    let missing = read_with(
        &mut calls,
        |calls| async move {
            calls.push("start");
            Ok::<_, &str>((calls, Some(doc! {})))
        },
        |_| Ok(None),
        |_, _| async { panic!("no originating command") },
    )
    .await
    .unwrap();
    assert_eq!(missing, None);
    assert_eq!(calls, ["start"]);
    let refused = read_with(
        &mut calls,
        |calls| async move {
            calls.push("start");
            Ok::<_, &str>((calls, Some(doc! {})))
        },
        |_| Err("corrupt start"),
        |_, _| async { panic!("a failed start read cannot authorize reconciliation") },
    )
    .await;
    assert_eq!(refused, Err("corrupt start"));
    assert_eq!(calls, ["start", "start"]);
}
