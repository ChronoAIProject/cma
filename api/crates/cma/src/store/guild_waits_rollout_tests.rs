//! What a process from before waits makes of the documents a newer one
//! writes, while both run and after going back: it reads neither, so it
//! gives no work up and starts none for them.
use super::*;
use crate::store::guild_runs::ending;
use cma_trigger::guild_shares::work::{GuildRunEnd, GuildRunEnding, GuildTokens};

/// The document of held work as it was read before waits, field by field.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Before {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    guild_workspace_id: String,
    agent_ref: String,
    work_item_id: String,
    ask_key: String,
    phase: String,
    run_id: Option<String>,
    fence: Option<i64>,
    ending: Option<EndingBefore>,
    question: Option<Document>,
    asked_at: DateTime,
    taken_at: Option<DateTime>,
    held_from: DateTime,
    keep_due: Option<DateTime>,
    attempts: i64,
    halted: Option<bool>,
    claim: i64,
    due_at: DateTime,
    lease_until: DateTime,
    expire_at: DateTime,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct EndingBefore {
    key: String,
    call: String,
    withheld: Option<bool>,
    word: Option<String>,
    counts: Option<bool>,
    again: Option<bool>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
}

const PHASES_BEFORE: [&str; 4] = ["claiming", "held", "finishing", "lost"];
const CALLS_BEFORE: [&str; 6] = [
    "done",
    "given_back",
    "failed",
    "waiting",
    "waiting_for_answer",
    "waiting_for_work",
];

/// Whether a process from before waits reads `row` as held work.
pub(super) fn read_before(row: &Document) -> bool {
    deserialize_from_document::<Before>(row.clone()).is_ok_and(|row| {
        let ending = row.ending.as_ref();
        PHASES_BEFORE.contains(&row.phase.as_str())
            && ending.is_none_or(|ending| CALLS_BEFORE.contains(&ending.call.as_str()))
    })
}

fn finishing(end: GuildRunEnd) -> Document {
    let now = DateTime::now();
    let ending = ending(&GuildRunEnding {
        key: "end-one".into(),
        end,
        tokens: Some(GuildTokens {
            input: 7,
            output: 9,
        }),
    });
    doc! {"_id":"gsh_one","document_schema_version":1_i64,"guild_workspace_id":"wsp_one",
    "agent_ref":"agt_one","work_item_id":"wki_one","ask_key":"claim-one","phase":"finishing",
    "run_id":"run_one","fence":7_i64,"claim":2_i64,"asked_at":now,"taken_at":now,
    "held_from":now,"keep_due":now,"lease_until":now,"due_at":now,"expire_at":now,
    "attempts":0_i64,"ending":ending}
}

#[test]
fn a_process_from_before_waits_reads_neither_a_wait_nor_work_given_up_for_one() {
    let requests = vec!["aar_one".to_owned()];
    let work = GuildWaitOpening {
        share_id: GuildShareId("gsh_one".into()),
        guild_workspace_id: "wsp_one".into(),
        agent_ref: "agt_one".into(),
        work_item_id: "wki_one".into(),
        run_id: "run_one".into(),
        requests: requests.clone(),
    };
    let mut wait = opened(&work, DateTime::now()).unwrap();
    wait.insert("_id", id(&work.run_id));
    assert!(!read_before(&wait));
    // Even one that had every field of held work.
    let mut full = finishing(GuildRunEnd::Waiting);
    full.insert("phase", WAITING);
    assert!(!read_before(&full));
    assert!(!read_before(&finishing(GuildRunEnd::WaitingForAccess {
        requests
    })));

    // The endings of before are still written as it reads them.
    let word = || "word".to_owned();
    for end in [
        GuildRunEnd::Done { withheld: false },
        GuildRunEnd::GivenBack {
            why: word(),
            counts: true,
        },
        GuildRunEnd::Failed {
            code: word(),
            again: true,
        },
        GuildRunEnd::Waiting,
        GuildRunEnd::WaitingForAnswer { ask_id: word() },
        GuildRunEnd::WaitingForWork,
    ] {
        assert!(read_before(&finishing(end)));
    }

    // Nor does it read work whose Agent was told that it can wait, in any
    // phase, so it never ends that work with the turn's last words.
    let mut told = finishing(GuildRunEnd::Done { withheld: false });
    told.insert("can_wait", true);
    assert!(!read_before(&told));
    told.insert("phase", "held");
    told.remove("ending");
    assert!(!read_before(&told));
    told.remove("can_wait");
    assert!(read_before(&told));

    // This process reads the wait it wrote, and a field added later.
    wait.insert("later", 1_i64);
    let read = deserialize_from_document::<Record>(wait).unwrap();
    assert_eq!(read.decode().unwrap().work, work);
}
