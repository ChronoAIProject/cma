use super::*;
use mongodb::bson::Bson;
use mongodb::error::{InsertManyError, WriteError, WriteFailure};

fn event(change: GuildWorkChange) -> GuildWorkEvent {
    GuildWorkEvent {
        event_id: "evt_1".into(),
        guild_workspace_id: "wsp_1".into(),
        sequence: Some(42),
        change,
    }
}

fn keys(row: &Document) -> Vec<&str> {
    row.keys().map(String::as_str).collect()
}

/// What every row starts with besides what its event says: it is still
/// to be acted on, at once, and nobody has reached for it.
fn unacted() -> Document {
    doc! {"pending":true,"act_at":DateTime::from_millis(0),"attempts":0_i64,"claim":0_i64}
}

#[test]
fn a_row_holds_the_ids_and_states_of_its_kind_and_nothing_else() {
    let expire_at = DateTime::from_millis(1_800_000_000_000);
    let common = doc! {"_id":"evt_1","document_schema_version":1_i64,"kind":"work_offered",
    "guild_workspace_id":"wsp_1","sequence":42_i64};
    let offered = event(GuildWorkChange::WorkOffered {
        work_item_id: "wrk_1".into(),
        candidates: vec!["agt_1".into(), "agt_2".into()],
    });
    let mut expected = common.clone();
    expected.insert("work_item_id", "wrk_1");
    expected.insert("agent_ids", vec!["agt_1", "agt_2"]);
    expected.extend(unacted());
    expected.insert("expire_at", expire_at);
    assert_eq!(document(&offered, expire_at), Some(expected));

    let ended = event(GuildWorkChange::RunEnded {
        work_item_id: "wrk_1".into(),
        run_id: "run_1".into(),
        state: "expired".into(),
    });
    let row = document(&ended, expire_at).unwrap();
    assert_eq!(row.get_str("kind").unwrap(), "run_ended");
    let fields = ["work_item_id", "run_id", "run_state"].map(|key| row.get_str(key).unwrap());
    assert_eq!(fields, ["wrk_1", "run_1", "expired"]);
    assert_eq!(row.len(), 13);

    let agent = event(GuildWorkChange::AgentChanged {
        agent_id: "agt_1".into(),
    });
    let row = document(&agent, expire_at).unwrap();
    assert_eq!(row.get_str("kind").unwrap(), "agent_changed");
    assert_eq!(
        row.get_array("agent_ids").unwrap(),
        &vec![Bson::from("agt_1")]
    );
    assert_eq!(row.len(), 11);

    let row = document(&event(GuildWorkChange::ConnectionChanged), expire_at).unwrap();
    let plain = [
        "_id",
        "document_schema_version",
        "kind",
        "guild_workspace_id",
        "sequence",
        "pending",
        "act_at",
        "attempts",
        "claim",
        "expire_at",
    ];
    assert_eq!(keys(&row), plain);
    assert_eq!(row.get_str("kind").unwrap(), "connection_changed");

    for stopped in [true, false] {
        let change = GuildWorkChange::WorkspaceStopChanged { stopped };
        let row = document(&event(change), expire_at).unwrap();
        assert_eq!(row.get_str("kind").unwrap(), "workspace_stop_changed");
        assert_eq!(row.get_bool("stopped").unwrap(), stopped);
        assert_eq!(row.len(), 11);
    }
}

#[test]
fn a_place_is_kept_only_where_one_was_given_and_fits() {
    let expire_at = DateTime::from_millis(1_800_000_000_000);
    let placed = |sequence| GuildWorkEvent {
        sequence,
        ..event(GuildWorkChange::ConnectionChanged)
    };
    let largest = i64::MAX as u64;
    let row = document(&placed(Some(largest)), expire_at).unwrap();
    assert_eq!(row.get_i64("sequence").unwrap(), i64::MAX);
    for without in [None, Some(largest + 1), Some(u64::MAX)] {
        let row = document(&placed(without), expire_at).unwrap();
        assert!(!row.contains_key("sequence"), "{without:?}");
    }
    // What cannot be kept is no row at all.
    let unkept = GuildWorkEvent {
        event_id: "evt 1".into(),
        ..event(GuildWorkChange::ConnectionChanged)
    };
    assert_eq!(document(&unkept, expire_at), None);
}

fn refused(codes: &[i32], unacknowledged: bool) -> mongodb::error::Error {
    let errors: Vec<serde_json::Value> = codes
        .iter()
        .enumerate()
        .map(|(index, code)| serde_json::json!({"index": index, "code": code, "errmsg": "fixture"}))
        .collect();
    let errors = match errors.is_empty() {
        true => serde_json::Value::Null,
        false => errors.into(),
    };
    let concern = match unacknowledged {
        true => {
            serde_json::json!({"code": 64, "codeName": "WriteConcernFailed", "errmsg": "fixture"})
        }
        false => serde_json::Value::Null,
    };
    let failure = serde_json::json!({"writeErrors": errors, "writeConcernError": concern});
    let failure: InsertManyError = serde_json::from_value(failure).unwrap();
    ErrorKind::InsertMany(failure).into()
}

#[test]
fn only_ids_recorded_already_are_passed_over() {
    assert_eq!(repeated(&refused(&[11_000], false)), Some(1));
    assert_eq!(
        repeated(&refused(&[11_000, 11_000, 11_000], false)),
        Some(3)
    );
    // Anything else among them, or a majority that did not acknowledge
    // what was written beside them, is a failure.
    assert_eq!(repeated(&refused(&[11_000, 121], false)), None);
    assert_eq!(repeated(&refused(&[13], false)), None);
    assert_eq!(repeated(&refused(&[11_000], true)), None);
    assert_eq!(repeated(&refused(&[], true)), None);
    assert_eq!(repeated(&refused(&[], false)), None);
    // A duplicate reported any other way was not this insert's.
    let wire = serde_json::json!({"code": 11_000, "errmsg": "fixture"});
    let write: WriteError = serde_json::from_value(wire).unwrap();
    let single: mongodb::error::Error = ErrorKind::Write(WriteFailure::WriteError(write)).into();
    assert_eq!(repeated(&single), None);
}

#[test]
fn serving_needs_every_action_on_the_collection() {
    let status = |collection: &str, actions: &[&str]| {
        doc! {"authInfo":{"authenticatedUsers":[{"user":"fixture","db":"fixture"}],
        "authenticatedUserPrivileges":[
            {"resource":{"db":"fixture","collection":collection},"actions":actions.to_vec()}]}}
    };
    assert!(authorized(&status(COLLECTION, &ACTIONS), "fixture").is_ok());
    assert!(authorized(&status("", &ACTIONS), "fixture").is_ok());
    for missing in ACTIONS {
        let held: Vec<_> = ACTIONS
            .into_iter()
            .filter(|action| *action != missing)
            .collect();
        assert!(
            authorized(&status(COLLECTION, &held), "fixture").is_err(),
            "{missing}"
        );
    }
    assert!(authorized(&status("guild_launch_grants", &ACTIONS), "fixture").is_err());
    assert!(authorized(&doc! {"authInfo":{"authenticatedUsers":[]}}, "fixture").is_err());
}

#[test]
fn a_row_reads_back_as_the_event_it_was_recorded_from() {
    let expire_at = DateTime::from_millis(1_800_000_000_000);
    let changes = [
        GuildWorkChange::WorkOffered {
            work_item_id: "wrk_1".into(),
            candidates: vec!["agt_1".into(), "agt_2".into()],
        },
        GuildWorkChange::RunEnded {
            work_item_id: "wrk_1".into(),
            run_id: "run_1".into(),
            state: "a_state_from_later".into(),
        },
        GuildWorkChange::AgentChanged {
            agent_id: "agt_1".into(),
        },
        GuildWorkChange::ConnectionChanged,
        GuildWorkChange::WorkspaceStopChanged { stopped: true },
        GuildWorkChange::WorkspaceStopChanged { stopped: false },
    ];
    for change in changes {
        let recorded = event(change);
        let row = document(&recorded, expire_at).unwrap();
        assert_eq!(super::event(&row), Some(recorded));
    }
    // An event that was given no place among its workspace's has none.
    let unplaced = GuildWorkEvent {
        sequence: None,
        ..event(GuildWorkChange::ConnectionChanged)
    };
    let row = document(&unplaced, expire_at).unwrap();
    assert_eq!(super::event(&row), Some(unplaced));

    // A row of a kind this version does not know, or one that lacks what
    // its kind needs, is not read as something else.
    let whole = document(&event(GuildWorkChange::ConnectionChanged), expire_at).unwrap();
    let mut later = whole.clone();
    later.insert("kind", "a_kind_from_later");
    assert_eq!(super::event(&later), None);
    let offer = GuildWorkChange::WorkOffered {
        work_item_id: "wrk_1".into(),
        candidates: vec!["agt_1".into()],
    };
    let offer = document(&event(offer), expire_at).unwrap();
    for (field, odd) in [
        ("work_item_id", Bson::Null),
        ("agent_ids", Bson::from("agt_1")),
        ("agent_ids", Bson::from(vec![Bson::Int64(1)])),
        ("guild_workspace_id", Bson::Int64(7)),
    ] {
        let mut row = offer.clone();
        row.insert(field, odd.clone());
        assert_eq!(super::event(&row), None, "{field} {odd}");
    }
}
