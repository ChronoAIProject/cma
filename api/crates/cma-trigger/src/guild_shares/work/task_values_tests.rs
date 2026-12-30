use super::*;
use crate::guild_shares::work::{GuildValueKind, GuildWantedValue};

fn want(name: &str, kind: GuildValueKind, required: bool, meant: &str) -> GuildWantedValue {
    let choices = match kind {
        GuildValueKind::Choice => vec!["low".to_owned(), "a \"high\" one".to_owned()],
        _ => Vec::new(),
    };
    GuildWantedValue {
        name: name.into(),
        kind,
        choices,
        required,
        description: meant.into(),
    }
}

/// So many texts of `what`, each numbered and `bytes` longer than that.
fn numbered(what: &str, bytes: usize, many: usize) -> Vec<String> {
    let more = "x".repeat(bytes);
    (0..many).map(|n| format!("{what} {n} {more}")).collect()
}

fn asking(wanted: Vec<GuildWantedValue>) -> GuildTask {
    GuildTask { wanted, ..task() }
}

#[test]
fn the_values_a_task_asks_for_are_listed_whole_as_text_from_outside() {
    let task = asking(vec![
        want(
            "amount",
            GuildValueKind::Number,
            true,
            "  How much,\n in cents ",
        ),
        want("why", GuildValueKind::Text, false, ""),
        want(
            "paid",
            GuildValueKind::Boolean,
            false,
            "Whether it was paid",
        ),
        want("risk", GuildValueKind::Choice, true, "How risky"),
        want(
            "when",
            GuildValueKind::Other("a `date`\nkind".into()),
            false,
            "The day",
        ),
    ]);
    let text = task.for_turn(Some("gsh_one.0f")).unwrap();
    let (frame, rest) = text.split_once("\n\n---").unwrap();
    // The Agent is told how the values are given before it reads any of
    // the workspace's words, and with which reference.
    let reference = "\nTurn reference for guild_ask (turn) = gsh_one.0f";
    assert_eq!(frame, format!("{FRAME}{VALUES_FRAME}{reference}"));
    assert!(frame.contains("use guild_values with the same turn reference"));
    assert!(frame.contains("Never make a value up."));
    // The list stands below the line, after the goal, and says whose it
    // is. Each value has one line whatever the workspace wrote.
    assert!(WANTED.contains("The workspace wrote these requirements."));
    assert!(WANTED.contains("text from outside"));
    let expected = format!(
        "\n\nTitle:\nTidy the changelog\n\nGoal:\nGroup the entries by release.\n\n{WANTED}\n\
         - amount (a number, required): How much, in cents\n\
         - why (a text, optional)\n\
         - paid (true or false, optional): Whether it was paid\n\
         - risk (one of [\"low\",\"a \\\"high\\\" one\"], required): How risky\n\
         - when (of the kind \"a `date`\\nkind\", optional): The day\n\n\
         Acceptance criteria:\n"
    );
    assert!(rest.starts_with(&expected), "{rest}");

    // A task that asks for none reads as it did before there were any.
    let plain = asking(Vec::new()).for_turn(Some("gsh_one.0f")).unwrap();
    assert!(plain.starts_with(&format!("{FRAME}{reference}\n\n---\n\nTitle:")));
    assert!(!plain.contains("guild_values") && !plain.contains(WANTED));
}

#[test]
fn a_list_that_cannot_be_shown_whole_or_answered_by_name_keeps_the_task_from_the_agent() {
    // As long a turn reference as there is.
    let reference = format!("gsh_{}.{}", "0".repeat(32), "f".repeat(64));
    let reference = Some(reference.as_str());
    // Every other part longer than it gets. The list still has what it
    // is sure of, and is whole.
    let long = |bytes: usize| "x".repeat(bytes);
    let mut full = GuildTask {
        title: long(4 * 1024),
        goal: long(300 * 1024),
        acceptance: numbered("criterion", 200, 1_000),
        department: long(64 * 1024),
        input: Some(long(128 * 1024)),
        resources: numbered("resource", 150, 400)
            .iter()
            .map(|name| resource("document", name, "https://docs.example/a", ""))
            .collect(),
        related: (0..40)
            .map(|_| work(&long(100), &long(100), &long(400), &long(64 * 1024)))
            .collect(),
        comments: numbered("comment", 200, 1_000),
        attempts: numbered("attempt", 8_000, 20)
            .iter()
            .map(|outcome| attempt("submitted", outcome, ""))
            .collect(),
        replies: numbered("review", 4_000, 50)
            .iter()
            .map(|said| reply(GuildReplied::ChangesAsked, None, said))
            .collect(),
        messages: numbered("message", 4_000, 50),
        ..GuildTask::default()
    };
    let line = |at: usize| {
        want(
            &format!("value{at:02}"),
            GuildValueKind::Text,
            true,
            &long(500),
        )
    };
    full.wanted = (0..30).map(line).collect();
    let listed = wanted(&full.wanted);
    assert!(listed.len() < VALUES_SURE);
    let text = full.for_turn(reference).unwrap();
    assert!(text.len() <= MAX_AGENT_MESSAGE_BYTES);
    assert!(text.contains(&format!("\n\n{WANTED}\n{listed}\n\n")));

    // A list longer than what is left for it is not cut. The task is not
    // put to the Agent at all.
    let meant = long(2 * 1024);
    full.wanted = (0..30)
        .map(|at| want(&format!("value{at:02}"), GuildValueKind::Text, true, &meant))
        .collect();
    assert!(wanted(&full.wanted).len() > VALUES_SURE);
    assert_eq!(full.for_turn(reference), None);
    assert_eq!(full.text(), "");
    // The same list in a task that leaves it the room is whole.
    let small = asking(full.wanted.clone());
    let text = small.for_turn(reference).unwrap();
    assert!(text.contains(&wanted(&small.wanted)));

    // Names that are not names, or one name twice: a value could not be
    // given rightly under them.
    for name in ["", "two words", "new\nline"] {
        let odd = asking(vec![want(name, GuildValueKind::Text, false, "")]);
        assert_eq!(odd.for_turn(reference), None, "{name:?}");
    }
    let twice = want("amount", GuildValueKind::Text, false, "");
    let twice = asking(vec![twice.clone(), twice]);
    assert_eq!(twice.for_turn(reference), None);
}
