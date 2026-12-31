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

    pub open spec fn indexed_title_optional_text_matches(first: Option<&str>, expected: Option<&str>) -> bool {
        match (first, expected) {
            (None, None) => true,
            (Some(first), Some(expected)) => first@ == expected@,
            _ => false,
        }
    }

    pub open spec fn indexed_title_source_rule(
        expected: TitleStart, rows: Seq<TitleSourceRow>, result: bool,
    ) -> bool {
        result <==> rows.len() == 4 && match rows[0] {
            TitleSourceRow::Started(first) =>
                first.turn == expected.turn && first.appended_at@ == expected.appended_at@
                && indexed_title_optional_text_matches(first.origin, expected.origin)
                && indexed_title_optional_text_matches(first.model, expected.model)
                && rows[1] == TitleSourceRow::Owner
                && rows[2] == TitleSourceRow::Agent
                && rows[3] == TitleSourceRow::Completed(expected.turn),
            _ => false,
        }
    }
}
