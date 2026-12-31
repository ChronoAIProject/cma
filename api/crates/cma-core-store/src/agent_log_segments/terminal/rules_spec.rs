verus! {

pub open spec fn terminal_message_rule(command: EndedCommand, fails: bool) -> bool {
    fails <==> {
        &&& command.terminal && !command.dispatched
        &&& command.first_message
        &&& command.waiting != Some(false)
    }
}

pub open spec fn terminal_writer_rule(segmented: Option<bool>, writer: ClosingWriter) -> bool {
    &&& (writer is Nobody <==> segmented is None)
    &&& (writer is Segmented <==> segmented == Some(true))
}

pub open spec fn terminal_position_rule(revision: u64, sequence: u64, position: ClosingPosition) -> bool {
    &&& (position is RevisionFull <==> revision == u64::MAX)
    &&& (position is SequenceFull <==> revision < u64::MAX && sequence == u64::MAX)
    &&& (position matches ClosingPosition::Next { revision: next, sequence: last } ==>
        next as int == revision + 1 && last as int == sequence + 1)
}

pub open spec fn terminal_row_rule(same: Option<bool>, row: RowEvidence) -> bool {
    row == match same {
        None => RowEvidence::Absent,
        Some(same) => if same { RowEvidence::Same } else { RowEvidence::Other },
    }
}

/// The log has the publication, and the receipt names no related row or its exact one.
pub open spec fn terminal_basis(facts: TerminalFacts) -> bool {
    &&& facts.receipt && facts.committed_at
    &&& facts.recorded == Some(true)
    &&& facts.related is Unneeded || facts.related is Same
}

/// The first row that is still to be read, after nothing before it failed.
pub open spec fn terminal_open(facts: TerminalFacts) -> bool {
    &&& facts.receipt && facts.committed_at
    &&& {
        ||| facts.recorded is None
        ||| facts.recorded == Some(true) && facts.related is Unread
        ||| terminal_basis(facts) && facts.command is Unread
    }
}

pub open spec fn terminal_evidence_rule(facts: TerminalFacts, evidence: TerminalEvidence) -> bool {
    &&& (evidence is Exact <==> terminal_basis(facts) && facts.command is Same)
    &&& (evidence is Corrupt <==> terminal_basis(facts) && facts.command is Other)
    &&& (evidence is Open <==> terminal_open(facts))
}
}
