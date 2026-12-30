use cma_core_store::command_guild_turn::{plan_query, read_grant, rules::Lookup};
use mongodb::bson::doc;

#[test]
fn query_is_exact_and_turn_must_fit_signed_storage() {
    assert_eq!(
        plan_query("agent-test", Some(i64::MAX as u64), Lookup::Steer),
        Some((
            doc! {
                "agent_id": "agent-test",
                "status": {"$in": ["admitted", "pending_startup", "queued", "running", "in_progress", "waiting_action"]},
                "record.work.dispatch.turn_sequence": i64::MAX,
                "record.receipt.envelope.authorization.authority_id": {"$regex": "^\\Qguild-launch:\\E"},
            },
            doc! {"_id": 0, "record.receipt.envelope.authorization.authority_id": 1},
        )),
    );
    assert!(plan_query("agent-test", Some(0), Lookup::Inspect).is_some());
    assert_eq!(
        plan_query("agent-test", Some(i64::MAX as u64 + 1), Lookup::Inspect),
        None,
    );
    assert_eq!(plan_query("agent-test", None, Lookup::Steer), None);
    assert_eq!(
        plan_query("agent-test", Some(7), Lookup::OtherCommand),
        None,
    );
}

#[test]
fn grant_keeps_the_exact_utf8_suffix_and_refuses_other_authorities() {
    let row = |authority| {
        doc! {
            "record": {"receipt": {"envelope": {"authorization": {"authority_id": authority}}}},
        }
    };
    assert_eq!(read_grant(&row("guild-launch:授権:7")), Some("授権:7"));
    assert_eq!(read_grant(&row("guild-launch:")), Some(""));
    assert_eq!(read_grant(&row("personal:guild-launch:7")), None);
    assert_eq!(read_grant(&row("guild-launch")), None);
    assert_eq!(read_grant(&doc! {"record": true}), None);
    assert_eq!(
        read_grant(
            &doc! {"record": {"receipt": {"envelope": {"authorization": {"authority_id": 7}}}}}
        ),
        None,
    );
}
