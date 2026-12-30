use super::*;
use serde_json::json;

fn want(name: &str, kind: GuildValueKind, required: bool) -> GuildWantedValue {
    let choices = match kind {
        GuildValueKind::Choice => vec!["low".to_owned(), "high".to_owned()],
        _ => Vec::new(),
    };
    GuildWantedValue {
        name: name.into(),
        kind,
        choices,
        required,
        description: String::new(),
    }
}

/// The list a workspace's own check is tried on, where it is published.
fn wanted() -> Vec<GuildWantedValue> {
    vec![
        want("amount", GuildValueKind::Number, true),
        want("why", GuildValueKind::Text, true),
        want("paid", GuildValueKind::Boolean, false),
        want("risk", GuildValueKind::Choice, false),
        want("when", GuildValueKind::Other("date".into()), true),
    ]
}

fn held(given: Value) -> Sorted {
    sorted(&wanted(), given.as_object().unwrap())
}

fn names(faults: &[GuildValueFault]) -> Vec<String> {
    faults.iter().map(|fault| format!("{fault:?}")).collect()
}

#[test]
fn a_set_is_held_against_the_list_as_the_workspace_holds_a_result() {
    // Every kind as it should be, and a name nobody asked for.
    let good = json!({"amount": 0, "why": "Late", "paid": false, "risk": "low",
        "when": "today", "more": [1]});
    let all = held(good);
    assert!(all.faults.is_empty());
    assert_eq!(all.unasked, ["more"]);
    let kept = json!({"amount": 0, "why": "Late", "paid": false, "risk": "low",
        "when": "today"});
    assert_eq!(Value::Object(all.kept), kept);

    // Nothing is as good as none where the workspace can do without, and
    // is passed on as nothing. A kind this version does not know is not
    // judged.
    let few = held(json!({"amount": 1.5, "why": "Late", "paid": null, "when": 3}));
    assert!(few.faults.is_empty() && few.unasked.is_empty());
    let kept = json!({"amount": 1.5, "why": "Late", "paid": null, "when": 3});
    assert_eq!(Value::Object(few.kept), kept);

    // What the workspace takes no result without: not there, nothing, or
    // an empty text, whatever kind it is.
    let none = [
        "Required(\"amount\")",
        "Required(\"why\")",
        "Required(\"when\")",
    ];
    assert_eq!(
        names(&held(json!({"amount": null, "why": ""})).faults),
        none
    );
    assert_eq!(names(&held(json!({})).faults), none);
    let empty = held(json!({"amount": "", "why": "x", "when": ""}));
    assert_eq!(
        names(&empty.faults),
        ["Required(\"amount\")", "Required(\"when\")"]
    );

    // Each kind that is not what it should be, by its name. A choice is
    // one of the workspace's texts letter for letter.
    let wrong = held(json!({"amount": "12", "why": 1, "paid": "yes", "risk": "Low", "when": 1}));
    assert_eq!(
        names(&wrong.faults),
        [
            "Number(\"amount\")",
            "Text(\"why\")",
            "Boolean(\"paid\")",
            "Choice(\"risk\")"
        ]
    );
    assert!(wrong.kept.keys().eq(["when"]));
    // An empty text is a text where one may be left out, and no number.
    let optional = [
        want("note", GuildValueKind::Text, false),
        want("count", GuildValueKind::Number, false),
    ];
    let given = json!({"note": "", "count": ""});
    let blank = sorted(&optional, given.as_object().unwrap());
    assert_eq!(names(&blank.faults), ["Number(\"count\")"]);
    assert_eq!(Value::Object(blank.kept), json!({"note": ""}));
}

#[test]
fn a_value_is_no_longer_than_an_answer_and_no_deeper_than_this_service_reads() {
    let fits = "é".repeat(MAX_VALUE_CHARS);
    let set = held(json!({"amount": 1, "why": fits, "when": 1}));
    assert!(set.faults.is_empty());
    // One character more is said to be one more, and none of it is kept.
    let long = "é".repeat(MAX_VALUE_CHARS + 1);
    let set = held(json!({"amount": 1, "why": long, "when": 1}));
    assert_eq!(
        set.faults,
        [GuildValueFault::Long {
            name: "why".into(),
            over: 1
        }]
    );
    assert!(!set.kept.contains_key("why"));

    // A value of a kind this version does not know may have parts, to a
    // depth. The names of its parts are texts of it too.
    let mut deep = json!(1);
    for _ in 0..MAX_VALUE_DEPTH {
        deep = json!([deep]);
    }
    let set = held(json!({"amount": 1, "why": "x", "when": deep.clone()}));
    assert!(set.faults.is_empty());
    let set = held(json!({"amount": 1, "why": "x", "when": {"more": deep}}));
    assert_eq!(set.faults, [GuildValueFault::Deep("when".into())]);
    let name = "n".repeat(MAX_VALUE_CHARS + 2);
    let set = held(json!({"amount": 1, "why": "x", "when": {name: 1}}));
    assert_eq!(
        set.faults,
        [GuildValueFault::Long {
            name: "when".into(),
            over: 2
        }]
    );
}

#[test]
fn all_values_together_are_no_more_than_a_result_holds() {
    // Four texts that each fit, and together do not.
    let many: Vec<GuildWantedValue> = (0..4)
        .map(|at| want(&format!("part{at}"), GuildValueKind::Text, false))
        .collect();
    let text = "a".repeat(15_000);
    let three = json!({"part0": text, "part1": text, "part2": text});
    let three = three.as_object().unwrap().clone();
    let room = MAX_VALUES_BYTES - written(&three).len();
    assert!(sorted(&many, &three).faults.is_empty());
    let mut four = three.clone();
    // `,"part3":""` is eleven bytes of the room.
    four.insert("part3".into(), json!("a".repeat(room - 11)));
    assert_eq!(written(&four).len(), MAX_VALUES_BYTES);
    assert!(sorted(&many, &four).faults.is_empty());
    four.insert("part3".into(), json!("a".repeat(room - 8)));
    assert_eq!(
        sorted(&many, &four).faults,
        [GuildValueFault::Large { over: 3 }]
    );
    // What nobody asked for does not count: it does not leave.
    let mut spare = three.clone();
    spare.insert("spare".into(), json!("a".repeat(MAX_VALUES_BYTES)));
    assert!(sorted(&many, &spare).faults.is_empty());
}

#[test]
fn a_list_is_answered_by_name_only_when_every_name_is_one_and_there_once() {
    assert!(wanted_readable(&[]));
    assert!(wanted_readable(&wanted()));
    let named = |name: &str| vec![want(name, GuildValueKind::Text, false)];
    assert!(wanted_readable(&named("A-z_0.9")));
    assert!(wanted_readable(&named(&"n".repeat(64))));
    for odd in ["", "two words", "new\nline", "naïve", "a/b", "`tick`"] {
        assert!(!wanted_readable(&named(odd)), "{odd:?}");
    }
    assert!(!wanted_readable(&named(&"n".repeat(65))));
    let mut twice = wanted();
    twice.push(want("amount", GuildValueKind::Text, false));
    assert!(!wanted_readable(&twice));
}

#[test]
fn what_is_kept_of_a_turn_shows_no_value_and_reads_only_as_it_is_written() {
    let kept = GuildValues {
        required: true,
        taken: Some(json!({"why": "a private reason", "amount": 4.5}).to_string()),
        unfit: 1,
        withheld: false,
    };
    assert_eq!(format!("{kept:?}"), "GuildValues");
    assert!(kept.readable() && GuildValues::default().readable());
    // Nor does a list show what a workspace wrote.
    let shown = format!("{:?}", wanted());
    assert!(!shown.contains("amount") && !shown.contains("low"));
    // It reads back as it was written, and a set that was not taken is
    // left out of what is written.
    let written = serde_json::to_value(&kept).unwrap();
    assert_eq!(
        serde_json::from_value::<GuildValues>(written).unwrap(),
        kept
    );
    let none = serde_json::to_value(GuildValues::default()).unwrap();
    assert_eq!(
        none,
        json!({"required": false, "unfit": 0, "withheld": false})
    );
    // A part this version does not know may change what the rest means.
    let later = json!({"required": false, "unfit": 0, "withheld": false, "later": 1});
    assert!(serde_json::from_value::<GuildValues>(later).is_err());

    // A set that was taken is values by name.
    for odd in ["[1]", "\"text\"", "4.5", "null", "{", ""] {
        let odd = GuildValues {
            taken: Some(odd.into()),
            ..kept.clone()
        };
        assert!(!odd.readable());
    }
    // And no more of them than a result holds.
    let most = |bytes: usize| {
        let text = "a".repeat(bytes - "{\"why\":\"\"}".len());
        GuildValues {
            taken: Some(json!({"why": text}).to_string()),
            ..kept.clone()
        }
    };
    assert!(most(MAX_VALUES_BYTES).readable());
    assert!(!most(MAX_VALUES_BYTES + 1).readable());
}
