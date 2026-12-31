use cma_core_store::agent_log_segments::terminal::rules::*;
use vstd::prelude::*;

verus! {

pub fn only_an_undispatched_ended_command_fails_its_message() {
    let ended = EndedCommand { terminal: true, dispatched: false, first_message: true, waiting: None };
    let unread = first_message_fails(ended);
    let waiting = first_message_fails(EndedCommand { waiting: Some(true), ..ended });
    let settled = first_message_fails(EndedCommand { waiting: Some(false), ..ended });
    let running = first_message_fails(EndedCommand { terminal: false, ..ended });
    let dispatched = first_message_fails(EndedCommand { dispatched: true, ..ended });
    let ordinary = first_message_fails(EndedCommand { first_message: false, ..ended });
    assert(unread && waiting && !settled && !running && !dispatched && !ordinary); // checks terminal_message_rule as log-terminal-message with log_terminal_client::only_an_undispatched_ended_command_fails_its_message in agent_log_terminal::only_an_undispatched_ended_command_fails_its_message
}

pub fn the_stored_format_selects_the_writer() {
    let gone = closing_writer(None);
    let legacy = closing_writer(Some(false));
    let segmented = closing_writer(Some(true));
    assert(gone is Nobody && legacy is Unsegmented && segmented is Segmented); // checks terminal_writer_rule as log-terminal-writer with log_terminal_client::the_stored_format_selects_the_writer in agent_log_terminal::the_stored_format_selects_the_writer
}

pub fn a_failed_message_advances_by_one() {
    let next = closing_position(7, 4);
    let revision = closing_position(u64::MAX, 4);
    let sequence = closing_position(7, u64::MAX);
    let both = closing_position(u64::MAX, u64::MAX);
    assert(next == ClosingPosition::Next { revision: 8, sequence: 5 } && revision is RevisionFull && sequence is SequenceFull && both is RevisionFull); // checks terminal_position_rule as log-terminal-position with log_terminal_client::a_failed_message_advances_by_one in agent_log_terminal::a_failed_message_advances_by_one
}

pub fn a_read_row_is_the_expected_one_or_not() {
    let absent = read_row(None);
    let other = read_row(Some(false));
    let same = read_row(Some(true));
    assert(absent is Absent && other is Other && same is Same); // checks terminal_row_rule as log-terminal-row with log_terminal_client::a_read_row_is_the_expected_one_or_not in agent_log_terminal::a_read_row_is_the_expected_one_or_not
}

pub fn every_row_proves_the_uncertain_commit() {
    let read = TerminalFacts { receipt: true, committed_at: true, recorded: Some(true), related: RowEvidence::Unneeded, command: RowEvidence::Same };
    let exact = terminal_evidence(read);
    let open = terminal_evidence(TerminalFacts { command: RowEvidence::Unread, ..read });
    let changed = terminal_evidence(TerminalFacts { command: RowEvidence::Other, ..read });
    let absent = terminal_evidence(TerminalFacts { command: RowEvidence::Absent, ..read });
    let related = terminal_evidence(TerminalFacts { related: RowEvidence::Other, ..read });
    let unrecorded = terminal_evidence(TerminalFacts { recorded: Some(false), ..read });
    let untimed = terminal_evidence(TerminalFacts { committed_at: false, ..read });
    assert(exact is Exact && open is Open && changed is Corrupt && absent is Unproved && related is Unproved && unrecorded is Unproved && untimed is Unproved); // checks terminal_evidence_rule as log-terminal-evidence with log_terminal_client::every_row_proves_the_uncertain_commit in agent_log_terminal::every_row_proves_the_uncertain_commit
}

}
