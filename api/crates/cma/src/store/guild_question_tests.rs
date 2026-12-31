use super::*;

fn row() -> Document {
    let now = DateTime::now();
    doc! {"_id":"gsh_one","document_schema_version":1_i64,"guild_workspace_id":"wsp_one",
    "agent_ref":"agt_one","work_item_id":"wki_one","ask_key":"claim-one","phase":"held",
    "run_id":"run_one","fence":7_i64,"claim":2_i64,"asked_at":now,"taken_at":now,
    "held_from":now,"keep_due":now,"lease_until":now,"due_at":now,"expire_at":now,
    "attempts":0_i64}
}

fn read(doc: Document) -> Option<GuildRun> {
    deserialize_from_document::<Record>(doc).ok()?.decode()
}

#[test]
fn guild_question_records_read_old_rows_and_recover_both_sides_of_a_pause() {
    assert_eq!(read(row()).unwrap().question, None);
    for state in [
        GuildQuestionState::Pending("screened".into()),
        GuildQuestionState::Posted("ask_one".into()),
        GuildQuestionState::Refused,
        GuildQuestionState::Limit,
        GuildQuestionState::Screen,
        GuildQuestionState::Over,
    ] {
        let q = GuildQuestion {
            renew_until: 30,
            fingerprint: "f".repeat(64),
            state,
        };
        let mut document = row();
        document.insert(
            "question",
            mongodb::bson::serialize_to_document(&q).unwrap(),
        );
        assert_eq!(read(document).unwrap().question, Some(q));
    }
    let wait = GuildRunEnding {
        key: "pause-one".into(),
        end: GuildRunEnd::WaitingForAnswer {
            ask_id: "ask_one".into(),
        },
        tokens: None,
    };
    let mut document = row();
    document.insert("phase", "finishing");
    document.insert("ending", ending(&wait));
    assert_eq!(read(document.clone()).unwrap().ending, Some(wait));
    document.get_document_mut("ending").unwrap().remove("word");
    assert!(read(document).is_none());

    let wait = GuildRunEnding {
        key: "pause-two".into(),
        end: GuildRunEnd::WaitingForAccess {
            requests: vec!["aar_one".into()],
        },
        tokens: None,
    };
    let mut document = row();
    document.insert("phase", "finishing");
    document.insert("ending", ending(&wait));
    assert_eq!(read(document.clone()).unwrap().ending, Some(wait));
    let stored = document.get_document_mut("ending").unwrap();
    stored.remove("requests");
    assert!(read(document).is_none());
}

#[test]
fn guild_question_reservation_checks_the_live_hold_and_fences_previous_claims() {
    let run = read(row()).unwrap();
    let q = GuildQuestion {
        renew_until: 30,
        fingerprint: "f".repeat(64),
        state: GuildQuestionState::Pending("$text".into()),
    };
    let (filter, update) = reservation(&run, &q).unwrap();
    assert_eq!(filter.get_str("run_id").unwrap(), "run_one");
    assert_eq!(filter.get_str("phase").unwrap(), "held");
    assert_eq!(filter.get_i64("fence").unwrap(), 7);
    assert_eq!(filter.get_str("ask_key").unwrap(), "claim-one");
    assert!(filter.contains_key("question") && filter.contains_key("halted"));
    assert!(filter
        .get_document("$expr")
        .unwrap()
        .to_string()
        .contains("$$NOW"));
    let set = update.get_document("$set").unwrap();
    assert_eq!(
        set.get_document("claim").unwrap(),
        &doc! {"$add":["$claim",1_i64]}
    );
    assert_eq!(
        set.get_document("expire_at").unwrap(),
        &server_in(2 * HOLD_SECONDS)
    );
    assert!(set
        .get_document("question")
        .unwrap()
        .contains_key("$literal"));
}
