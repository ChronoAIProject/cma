use super::*;

/// A record of held work as this service has always written one.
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

fn stored(values: &GuildValues) -> Document {
    mongodb::bson::serialize_to_document(values).unwrap()
}

#[test]
fn values_kept_with_a_record_are_read_with_it_and_only_as_this_service_writes_them() {
    // A record from before work asked for values has none.
    assert_eq!(read(row()).unwrap().values, None);
    let taken = GuildValues {
        required: true,
        taken: Some(r#"{"amount":4.5,"why":"Late"}"#.into()),
        unfit: 1,
        withheld: false,
    };
    let none = GuildValues {
        required: false,
        taken: None,
        unfit: 2,
        withheld: true,
    };
    for values in [taken.clone(), none, GuildValues::default()] {
        let mut document = row();
        document.insert("values", stored(&values));
        assert_eq!(read(document).unwrap().values, Some(values));
    }
    // They stay with the work while its ending is told.
    let done = GuildRunEnding {
        key: "end-one".into(),
        end: GuildRunEnd::Done { withheld: false },
        tokens: None,
    };
    let mut document = row();
    document.insert("values", stored(&taken));
    document.insert("phase", "finishing");
    document.insert("ending", ending(&done));
    let finishing = read(document).unwrap();
    assert_eq!(finishing.values, Some(taken.clone()));
    assert_eq!(finishing.ending, Some(done));

    // A part of them this version does not know, a set that is not
    // values by name or is more than a result holds, a count that is
    // none, and one that is left out.
    let mut later = stored(&taken);
    later.insert("later", true);
    let mut listed = stored(&taken);
    listed.insert("taken", "[4.5]");
    let mut long = stored(&taken);
    long.insert("taken", format!("{{\"why\":\"{}\"}}", "a".repeat(60_000)));
    let mut counted = stored(&taken);
    counted.insert("unfit", -1_i64);
    let partial = doc! {"required":true,"withheld":false};
    let odd = [later, listed, long, counted, partial];
    for (case, odd) in odd.into_iter().enumerate() {
        let mut document = row();
        document.insert("values", odd);
        assert!(read(document).is_none(), "{case}");
    }

    // Work that was only asked for has no turn that could have given any.
    let mut asked = row();
    asked.insert("phase", "claiming");
    asked.remove("run_id");
    asked.remove("fence");
    assert!(read(asked.clone()).is_some());
    asked.insert("values", stored(&taken));
    assert!(read(asked).is_none());
}
