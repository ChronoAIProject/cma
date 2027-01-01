use std::collections::HashMap;

use cma_core_store::agent_commands::{
    batch_settlement::{
        commands_by_agent,
        rules::{budget_may_exist, reservation_is_released, retirement_is_valid},
        stage_interruptions, CommandNamespaces, InterruptionBatch, RetiredAgentSettlement,
    },
    lane_records, records,
};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommand, AgentResponseStatus, CommandClaim, CommandLane,
    CommandLease, CommandLedgerError,
};
use mongodb::{
    bson::{doc, Document},
    Namespace,
};

use crate::{queued_interrupt::command, turn_cancel::stop};

const AT: &str = "2026-09-05T00:32:00Z";

#[derive(Default)]
struct Writes(Vec<(String, Document, Document)>);

impl InterruptionBatch for Writes {
    fn update_one(&mut self, rows: Namespace, filter: Document, update: Document) {
        self.0.push((rows.coll, filter, update));
    }
}

fn namespaces() -> CommandNamespaces {
    CommandNamespaces {
        commands: Namespace::new("cma", "commands"),
        lanes: Namespace::new("cma", "lanes"),
    }
}

/// A command that no worker has sent.
fn waiting() -> AdmittedAgentCommand {
    command(AgentCommand::message("next"))
        .record(3, 9, None)
        .unwrap()
}

/// The lane of both commands, with the lease of `held`.
fn lanes(held: &AdmittedAgentCommand, last_order: u64) -> HashMap<String, Document> {
    let envelope = &held.receipt.envelope;
    let lane = CommandLane {
        last_order,
        next_fence: 3,
        lease: Some(CommandLease {
            claim: CommandClaim {
                agent_id: envelope.agent_id.clone(),
                command_id: envelope.command_id.clone(),
                holder: "worker".into(),
                fence: 2,
            },
            expires_at: AT.into(),
        }),
    };
    let mut row = lane_records::fields(&lane).unwrap();
    row.insert("_id", envelope.agent_id.as_str());
    HashMap::from([(envelope.agent_id.to_string(), row)])
}

#[test]
fn a_retirement_needs_its_operation_and_a_later_cutoff() {
    assert!(retirement_is_valid(true, true, 6, 5, true));
    assert!(retirement_is_valid(true, true, 5, 5, false));
    assert!(!retirement_is_valid(false, true, 6, 5, false));
    assert!(!retirement_is_valid(true, false, 6, 5, false));
    assert!(!retirement_is_valid(true, true, 5, 5, true));
    assert!(!retirement_is_valid(true, true, 4, 5, false));
}

#[test]
fn only_rows_that_were_read_rule_a_budget_out() {
    assert!(budget_may_exist(None));
    assert!(budget_may_exist(Some(true)));
    assert!(!budget_may_exist(Some(false)));
}

#[test]
fn a_sent_command_keeps_its_reservation() {
    for read in [None, Some(true), Some(false)] {
        assert!(!reservation_is_released(true, read));
        assert_eq!(reservation_is_released(false, read), read != Some(false));
    }
}

#[test]
fn a_command_outside_the_batch_is_refused() {
    let stop = stop();
    let id = stop.agent.id.as_str();
    let rows = || vec![records::document(&stop.message).unwrap()];
    // The message was admitted at entry 5 and sent at entry 6.
    for (event_cursor, accepted) in [(6, true), (5, false), (4, false)] {
        let target = RetiredAgentSettlement {
            previous_agent: &stop.agent,
            op_id: "retire",
            op_fence: 4,
            event_cursor,
        };
        let found = commands_by_agent(rows(), &HashMap::from([(id, &target)]));
        assert_eq!(found.is_ok(), accepted);
        if let Err(error) = found {
            assert_eq!(error, CommandLedgerError::Conflict);
        }
    }
    assert_eq!(
        commands_by_agent(rows(), &HashMap::new()),
        Err(CommandLedgerError::Corrupt)
    );
}

#[test]
fn a_batch_writes_each_command_and_then_its_lane() {
    let stop = stop();
    let waiting = waiting();
    let target = RetiredAgentSettlement {
        previous_agent: &stop.agent,
        op_id: "retire",
        op_fence: 4,
        event_cursor: 11,
    };
    let targets = HashMap::from([(stop.agent.id.as_str(), &target)]);
    let rows = vec![
        records::document(&stop.message).unwrap(),
        records::document(&waiting).unwrap(),
    ];
    let grouped = commands_by_agent(rows, &targets).unwrap();
    let key = format!("command:{}", waiting.receipt.envelope.command_id);
    let read = HashMap::from([(key, Document::new())]);
    for (budgets, released) in [(None, 1), (Some(read), 1), (Some(HashMap::new()), 0)] {
        let mut writes = Writes::default();
        let unused = stage_interruptions(
            grouped.clone(),
            lanes(&stop.message, 3),
            (&targets, AT),
            budgets,
            &namespaces(),
            &mut writes,
        )
        .unwrap();
        // Only the command that was never sent gives its reservation back.
        assert_eq!(unused.len(), released);
        for command in &unused {
            assert_eq!(command.receipt, waiting.receipt);
            assert_eq!(command.status, AgentResponseStatus::Cancelled);
        }
        let places: Vec<_> = writes.0.iter().map(|write| write.0.as_str()).collect();
        assert_eq!(places, ["commands", "commands", "lanes"]);
        for (stored, (_, filter, update)) in [&stop.message, &waiting].into_iter().zip(&writes.0) {
            assert_eq!(
                filter,
                &doc! {
                    "_id": stored.receipt.envelope.command_id.as_str(),
                    "revision": stored.revision as i64,
                    "status": { "$in": records::UNFINISHED },
                    "channel_history_seal": { "$exists": false },
                }
            );
            let fields = update.get_document("$set").unwrap();
            assert_eq!(fields.get_str("status").unwrap(), records::INTERRUPTED);
            assert_eq!(
                fields.get_i64("revision").unwrap(),
                stored.revision as i64 + 1
            );
            assert_eq!(
                fields.get_document("interruption").unwrap(),
                &doc! {
                    "op_id": "retire", "op_fence": 4_i64, "event_cursor": 11_i64,
                    "turn_sequence": 7_i64,
                    "runtime_generation": stop.agent.conversation.runtime_generation.map(|value| value as i64),
                    "at": AT,
                }
            );
        }
        let (_, filter, update) = &writes.0[2];
        assert_eq!(filter, &doc! { "_id": stop.agent.id.as_str() });
        let lane = update.get_document("$set").unwrap();
        assert!(lane.get("lease").unwrap().as_null().is_some());
        assert_eq!(lane.get_i64("last_order").unwrap(), 3);
    }
}

#[test]
fn a_lane_that_does_not_know_a_command_is_corrupt() {
    let stop = stop();
    let target = RetiredAgentSettlement {
        previous_agent: &stop.agent,
        op_id: "retire",
        op_fence: 4,
        event_cursor: 11,
    };
    let targets = HashMap::from([(stop.agent.id.as_str(), &target)]);
    let rows = vec![records::document(&waiting()).unwrap()];
    let grouped = commands_by_agent(rows, &targets).unwrap();
    // The command has order 3. The lane is absent, or it gave out only two orders.
    for lanes in [HashMap::new(), lanes(&stop.message, 2)] {
        let mut writes = Writes::default();
        let result = stage_interruptions(
            grouped.clone(),
            lanes,
            (&targets, AT),
            None,
            &namespaces(),
            &mut writes,
        );
        assert_eq!(result, Err(CommandLedgerError::Corrupt));
        assert!(writes.0.is_empty());
    }
}
