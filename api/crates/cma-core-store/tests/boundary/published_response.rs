use cma_core_store::agent_commands::published_response::{read_with, rules::candidate_key};
use layer2_core::ids::AgentCommandId;
use mongodb::bson::doc;

#[test]
fn the_exact_origin_and_agent_form_the_command_key() {
    let key = candidate_key(Some(91), "agent-17").unwrap();
    assert_eq!(key.origin, 91);
    assert_eq!(key.agent, "agent-17");
    assert!(candidate_key(None::<u64>, "agent-17").is_none());
}

#[tokio::test]
async fn reads_the_start_then_the_exact_command_on_the_same_port() {
    let mut session_trace = vec!["caller"];
    let row = read_with(
        &mut session_trace,
        "agent-17",
        |trace| async {
            trace.push("start");
            Ok::<_, &str>((trace, Some(doc! { "origin": "command-91" })))
        },
        |row| {
            Ok(Some(AgentCommandId(
                row.get_str("origin").unwrap().to_owned(),
            )))
        },
        |trace, key| async move {
            assert_eq!(trace.as_slice(), ["caller", "start"]);
            assert_eq!(key.agent, "agent-17");
            assert_eq!(key.origin.as_str(), "command-91");
            trace.push("command");
            Ok(Some(
                doc! { "_id": key.origin.as_str(), "agent_id": key.agent },
            ))
        },
    )
    .await;
    assert_eq!(
        row,
        Ok(Some(doc! { "_id": "command-91", "agent_id": "agent-17" }))
    );
    assert_eq!(session_trace, ["caller", "start", "command"]);
}

#[tokio::test]
async fn missing_start_missing_origin_and_read_failures_stop_the_lookup() {
    let failed_start = read_with(
        (),
        "agent-17",
        |()| async { Err("start read failed") },
        |_| panic!("a failed start read cannot be decoded"),
        |(), _| async { panic!("a failed start read cannot select a command") },
    )
    .await;
    assert_eq!(failed_start, Err("start read failed"));

    let missing_start = read_with(
        (),
        "agent-17",
        |()| async { Ok::<_, &str>(((), None)) },
        |_| panic!("an absent start cannot be decoded"),
        |(), _| async { panic!("an absent start cannot select a command") },
    )
    .await;
    assert_eq!(missing_start, Ok(None));

    for (decoded, expected) in [(Ok(None), Ok(None)), (Err("bad start"), Err("bad start"))] {
        let missing = read_with(
            (),
            "agent-17",
            |()| async { Ok(((), Some(doc! {}))) },
            |_| decoded,
            |(), _| async { panic!("no decoded origin can select a command") },
        )
        .await;
        assert_eq!(missing, expected);
    }

    for command in [Ok(None), Err("command read failed")] {
        let response = command.clone();
        let read = read_with(
            (),
            "agent-17",
            |()| async { Ok(((), Some(doc! {}))) },
            |_| Ok(Some(AgentCommandId("command-91".to_owned()))),
            |(), _| async move { response },
        )
        .await;
        assert_eq!(read, command);
    }
}
