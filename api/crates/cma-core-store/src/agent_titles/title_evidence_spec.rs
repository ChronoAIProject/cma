verus! {
    pub open spec fn indexed_title_plan_rule(turn: u64, facts: IndexedTitleFacts, result: IndexedTitlePlan) -> bool {
        let ready = facts.eligible && facts.completed && facts.owner.is_some()
            && matches!(facts.answer, Some(TitleMessage::Agent(_))) && facts.end.is_some();
        match result {
            IndexedTitlePlan::Corrupt => facts.turn != turn,
            IndexedTitlePlan::Skip => facts.turn == turn && !ready,
            IndexedTitlePlan::Read(points) =>
                facts.turn == turn && ready
                && (match facts.answer {
                    Some(TitleMessage::Agent(answer)) =>
                        points@ =~= seq![turn, facts.owner.unwrap(), answer, facts.end.unwrap()],
                    _ => false,
                }),
        }
    }

    pub open spec fn indexed_title_source_rule(
        expected: TitleStart, rows: Seq<TitleSourceRow>, result: bool,
    ) -> bool {
        result <==> rows.len() == 4 && match rows[0] {
            TitleSourceRow::Started(first) =>
                (first.turn, first.origin, first.model, first.appended_at)
                    == (expected.turn, expected.origin, expected.model, expected.appended_at)
                && rows[1] == TitleSourceRow::Owner
                && rows[2] == TitleSourceRow::Agent
                && rows[3] == TitleSourceRow::Completed(expected.turn),
            _ => false,
        }
    }
}
