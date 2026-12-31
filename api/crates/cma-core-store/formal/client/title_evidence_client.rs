use cma_core_store::agent_titles::title_evidence::*;
use vstd::prelude::*;

verus! {
    fn plan(requested: u64, facts: IndexedTitleFacts) {
        let certified = IndexedTitleFacts {
            turn: 5, eligible: true, completed: true, owner: Some(6),
            answer: Some(TitleMessage::Agent(9)), end: Some(12),
        };
        let accepted = indexed_title_plan(5, certified);
        let ghost exact = match accepted {
            IndexedTitlePlan::Read(points) => points@ =~= seq![5u64, 6u64, 9u64, 12u64],
            _ => false,
        };
        assert(exact); // checks indexed_title_plan_rule with title_evidence_client::plan in title_evidence::exact_certified_points_follow_identity_before_eligibility
        let wrong = indexed_title_plan(4, IndexedTitleFacts { eligible: false, ..certified });
        assert(wrong == IndexedTitlePlan::Corrupt);
        let owner_answer = indexed_title_plan(5, IndexedTitleFacts {
            answer: Some(TitleMessage::Owner), ..certified
        });
        assert(owner_answer == IndexedTitlePlan::Skip);
        let actual = indexed_title_plan(requested, facts);
        if let IndexedTitlePlan::Read(points) = actual {
            assert(facts.turn == requested && points@[0] == requested);
            assert(facts.owner == Some(points@[1]) && facts.end == Some(points@[3]));
        }
    }

    fn witness(expected: TitleStart, rows: &[TitleSourceRow]) {
        let fixture = TitleStart { turn: 5, origin: Some("origin"), model: Some("model"), appended_at: "time" };
        let wrong = [TitleSourceRow::Started(fixture), TitleSourceRow::Agent,
            TitleSourceRow::Agent, TitleSourceRow::Completed(5)];
        let refused = indexed_title_source(fixture, &wrong);
        assert(!refused); // checks indexed_title_source_rule with title_evidence_client::witness in title_evidence::ordered_source_points_must_witness_the_certified_turn
        let exact = [TitleSourceRow::Started(fixture), TitleSourceRow::Owner,
            TitleSourceRow::Agent, TitleSourceRow::Completed(5)];
        let accepted = indexed_title_source(fixture, &exact);
        assert(accepted);
        let actual = indexed_title_source(expected, rows);
        if actual {
            assert(rows@.len() == 4);
            assert(rows@[1] == TitleSourceRow::Owner && rows@[2] == TitleSourceRow::Agent);
            assert(rows@[3] == TitleSourceRow::Completed(expected.turn));
        }
    }
}
