//! Every joined choice refuses when one of its parts fails, and a part that can fail is read only after the parts before it.

use cma_core_store::agent_log_segments::writer_readback::rules::retained_log_applies;
use cma_core_store::agent_worktree_recovery::rules::recovery_is_proved;
use cma_core_store::sandbox_storage::{
    agent_records::rules::{agent_row_agrees, AgentRowColumns},
    retirement_log_tail::rules::retirement_tail_row,
    sandbox_records::rules::{admitted_profile_agrees, sandbox_row_agrees},
};
use cma_core_store::work_schema::envelope::rules::names_kind_and_phase;
use cma_core_store::workspace_removal_cascade::rules::parents_are_locked;
use cma_core_store::workspace_removal_children::rules::{
    victim_verdict, VictimAgentAdmission, VictimVerdict,
};
use cma_core_store::workspaces::rules::{workspace_row_agrees, WorkspaceRowColumns};
use std::cell::Cell;

type Read = Result<bool, &'static str>;

/// A part that answers once and counts its reads.
fn counted(reads: &Cell<u32>, answer: Read) -> impl FnOnce() -> Read + '_ {
    move || {
        reads.set(reads.get() + 1);
        answer
    }
}

#[test]
fn an_agent_of_a_removal_needs_its_scope_and_its_settled_delete() {
    use VictimAgentAdmission::{InconsistentLineage, Live, RequireSettledDelete};
    use VictimVerdict::{Accepted, Foreign, Unsettled};
    for (belongs, admission, settled, verdict, read) in [
        (false, Live, true, Foreign, 0),
        (false, RequireSettledDelete, true, Foreign, 0),
        (true, InconsistentLineage, true, Foreign, 0),
        (true, Live, false, Accepted, 0),
        (true, RequireSettledDelete, false, Unsettled, 1),
        (true, RequireSettledDelete, true, Accepted, 1),
    ] {
        let reads = Cell::new(0);
        let found = victim_verdict(belongs, admission, || {
            reads.set(reads.get() + 1);
            settled
        });
        assert_eq!((found, reads.get()), (verdict, read), "{admission:?}");
    }
}

#[test]
fn both_parents_of_a_removal_are_locked() {
    assert!(parents_are_locked(1, 1));
    for (sandboxes, workspaces) in [(0, 0), (1, 0), (0, 1), (2, 1), (1, 2)] {
        assert!(!parents_are_locked(sandboxes, workspaces));
    }
}

#[test]
fn a_recovery_needs_its_agent_and_both_worktrees() {
    for (agent, retained, successor, proved, read) in [
        (true, Ok(true), Ok(true), Ok(true), (1, 1)),
        (false, Ok(true), Ok(true), Ok(false), (0, 0)),
        (false, Err("retained"), Ok(true), Ok(false), (0, 0)),
        (true, Ok(false), Err("successor"), Ok(false), (1, 0)),
        (true, Err("retained"), Ok(true), Err("retained"), (1, 0)),
        (true, Ok(true), Ok(false), Ok(false), (1, 1)),
        (true, Ok(true), Err("successor"), Err("successor"), (1, 1)),
    ] {
        let (first, second) = (Cell::new(0), Cell::new(0));
        let found = recovery_is_proved(
            agent,
            counted(&first, retained),
            counted(&second, successor),
        );
        assert_eq!((found, (first.get(), second.get())), (proved, read));
    }
}

#[test]
fn a_legacy_row_is_not_decoded_for_a_receipt() {
    for (legacy, source, applies, read) in [
        (true, Ok(true), Ok(false), 0),
        (true, Err("row"), Ok(false), 0),
        (false, Ok(true), Ok(true), 1),
        (false, Ok(false), Ok(false), 1),
        (false, Err("row"), Err("row"), 1),
    ] {
        let reads = Cell::new(0);
        let found = retained_log_applies(legacy, counted(&reads, source));
        assert_eq!((found, reads.get()), (applies, read));
    }
}

#[test]
fn one_foreign_group_of_columns_refuses_an_agent_row() {
    let all = AgentRowColumns {
        texts: true,
        shard: true,
        state: true,
        lease: true,
        numbers: true,
    };
    assert!(agent_row_agrees(all));
    let foreign: [fn(&mut AgentRowColumns); 5] = [
        |row| row.texts = false,
        |row| row.shard = false,
        |row| row.state = false,
        |row| row.lease = false,
        |row| row.numbers = false,
    ];
    for change in foreign {
        let mut row = all;
        change(&mut row);
        assert!(!agent_row_agrees(row), "{row:?}");
    }
}

#[test]
fn a_foreign_sandbox_row_is_refused_before_its_generation() {
    for (identity, generation, progress, hint, agrees, read) in [
        (true, Ok(true), true, true, Ok(true), 1),
        (false, Err("generation"), true, true, Ok(false), 0),
        (true, Err("generation"), false, false, Err("generation"), 1),
        (true, Ok(false), true, true, Ok(false), 1),
        (true, Ok(true), false, true, Ok(false), 1),
        (true, Ok(true), true, false, Ok(false), 1),
    ] {
        let reads = Cell::new(0);
        let found = sandbox_row_agrees(identity, counted(&reads, generation), progress, hint);
        assert_eq!((found, reads.get()), (agrees, read));
    }
}

#[test]
fn an_admitted_profile_needs_its_revision_content_and_digest() {
    assert!(admitted_profile_agrees(true, true, true));
    for (named, valid, digest) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        assert!(!admitted_profile_agrees(named, valid, digest));
    }
}

#[test]
fn a_stored_lease_names_its_kind_and_its_phase() {
    assert!(names_kind_and_phase(true, true));
    for (kind, phase) in [(true, false), (false, true), (false, false)] {
        assert!(!names_kind_and_phase(kind, phase));
    }
}

#[test]
fn one_foreign_column_refuses_a_workspace_row() {
    let all = WorkspaceRowColumns {
        texts: true,
        shard: true,
        origin_index: true,
        origin_launch: true,
        origin_operation: true,
        removed_at: true,
        lease_expiry: true,
        counters: true,
    };
    assert!(workspace_row_agrees(all));
    let foreign: [fn(&mut WorkspaceRowColumns); 8] = [
        |row| row.texts = false,
        |row| row.shard = false,
        |row| row.origin_index = false,
        |row| row.origin_launch = false,
        |row| row.origin_operation = false,
        |row| row.removed_at = false,
        |row| row.lease_expiry = false,
        |row| row.counters = false,
    ];
    for change in foreign {
        let mut row = all;
        change(&mut row);
        assert!(!workspace_row_agrees(row), "{row:?}");
    }
}

#[test]
fn a_tail_needs_its_header_and_its_decoded_entry() {
    assert!(retirement_tail_row(true, Some(true)));
    for (header, entry) in [
        (false, Some(true)),
        (true, Some(false)),
        (true, None),
        (false, None),
    ] {
        assert!(!retirement_tail_row(header, entry));
    }
}
