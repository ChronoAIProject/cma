verus! {

pub open spec fn transcript_source_index_rule(
    positions: Seq<u64>, requested: u64, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => {
            &&& index < positions.len() && positions[index as int] == requested
            &&& forall|i: int| 0 <= i < index ==> #[trigger] positions[i] != requested
        },
        None => forall|i: int| 0 <= i < positions.len() ==> #[trigger] positions[i] != requested,
    }
}

pub open spec fn transcript_start_matches_rule(expected: Start<'_>, observed: Start<'_>, result: bool) -> bool {
    result <==> (expected.sequence == observed.sequence
        && expected.at@ == observed.at@
        && same_transcript_text(expected.origin, observed.origin)
        && same_transcript_text(expected.model, observed.model))
}

pub open spec fn same_transcript_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn transcript_metadata_matches_rule(turn: u64, observed: u64, result: bool) -> bool {
    result <==> (observed as int - turn as int == 0)
}

pub open spec fn terminal_kind(
    expected: Ending<'_>, observed: Ending<'_>, source_completed: bool, lost_frames: u64,
) -> bool {
    match expected {
        Ending::Completed => source_completed && observed is Completed,
        Ending::Failed { class, detail } => match observed {
            Ending::Completed => source_completed && lost_frames != 0,
            Ending::Failed { class: stored_class, detail: stored_detail } =>
                class@ == stored_class@ && detail@ == stored_detail@,
            Ending::Interrupted => false,
        },
        Ending::Interrupted => observed is Interrupted,
    }
}

pub open spec fn transcript_terminal_matches_rule(
    turn: u64, observed_turn: u64, expected: End<'_>, observed: End<'_>,
    source_completed: bool, lost_frames: u64, result: bool,
) -> bool {
    result <==> (observed_turn == turn && expected.at@ == observed.at@
        && terminal_kind(expected.ending, observed.ending, source_completed, lost_frames))
}

pub open spec fn transcript_visibility_rule(
    metadata: Option<u64>, ending: Option<u64>, watermark: u64, owner: u64, turn: u64,
    result: Visibility,
) -> bool {
    &&& (result.metadata <==> (exists|seq: u64| metadata == Some(seq) && seq <= watermark))
    &&& (result.active <==> (exists|seq: u64| ending == Some(seq) && watermark < seq))
    &&& (result.echo_owner <==> owner < turn)
}

}
