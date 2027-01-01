use cma_core_store::agent_title_state::mutation::rules::Source;
use cma_core_store::agent_titles::rules::*;
use vstd::prelude::*;

verus! {
    fn page() {
        let last = title_page_lookahead(200, 200, None);
        assert(last == Some(201i64)); // checks title_page_rule with agent_titles_client::page in agent_titles::a_page_reads_one_extra_row_within_its_limits
        let zero = title_page_lookahead(0, 200, None);
        let oversized = title_page_lookahead(201, 200, None);
        assert(zero.is_none() && oversized.is_none());
        proof! { reveal_strlit(""); }
        let empty = title_page_lookahead(10, 200, Some(""));
        assert(empty.is_none());
    }

    fn candidate(due: bool) {
        let fallback = TitleCandidate { attempt: TitleAttempt::Retained(None), retry_due: true, stored: Some(Source::Fallback) };
        let blocked = title_candidate_needed(fallback);
        assert(!blocked); // checks title_candidate_rule with agent_titles_client::candidate in agent_titles::an_unknown_attempt_blocks_only_a_replacement
        let unknown = title_candidate_needed(TitleCandidate { attempt: TitleAttempt::LegacyUnknown, ..fallback });
        assert(!unknown);
        let untitled = title_candidate_needed(TitleCandidate { stored: None, ..fallback });
        assert(untitled);
        let known = TitleCandidate { attempt: TitleAttempt::Retained(Some("title")), retry_due: false, ..fallback };
        let replaced = title_candidate_needed(known);
        assert(replaced);
        let generated = title_candidate_needed(TitleCandidate { stored: Some(Source::Generated), ..known });
        let user = title_candidate_needed(TitleCandidate { stored: Some(Source::User), ..known });
        assert(!generated && !user);
        let waiting = title_candidate_needed(TitleCandidate { attempt: TitleAttempt::Ready, retry_due: due, ..known });
        assert(waiting == due);
    }

    fn source() {
        let segmented = title_source(true);
        assert(segmented is Indexed); // checks title_source_rule with agent_titles_client::source in agent_titles::a_segmented_log_never_uses_the_complete_reader
        let legacy = title_source(false);
        assert(legacy is PrefixThenComplete);
    }

    fn agent_read(needed_proof: Option<bool>) {
        let same = |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == *right) { *left == *right };
        let expected = 7u64;
        let other = 8u64;
        let changed = title_read(&expected, &other, needed_proof, same);
        assert(changed is Changed); // checks title_read_rule with agent_titles_client::agent_read in agent_titles::a_changed_agent_refuses_before_the_integrity_proof
        let proved = title_read(&expected, &expected, Some(true), same);
        let complete = title_read(&expected, &expected, None, same);
        assert(proved is Read && complete is Read);
        let unproved = title_read(&expected, &expected, Some(false), same);
        assert(unproved is ReadComplete);
    }

    proof fn title_read_has_one_answer<'a, A, F: Fn(&'a A, &'a A) -> bool>(
        expected: &'a A, stored: &'a A, needed: Option<bool>, same: F,
        one: TitleRead, other: TitleRead,
    )
        requires title_read_single_answer(stored, expected, same),
            title_read_rule(expected, stored, needed, same, one),
            title_read_rule(expected, stored, needed, same, other),
        ensures one == other,
    {
    }

    fn a_vague_title_comparison_is_refused() {
        let stored = 8u64;
        let expected = 7u64;
        let vague = |left: &u64, right: &u64| -> (same: bool) ensures true { false };
        assert(vague.ensures((&stored, &expected), true) && vague.ensures((&stored, &expected), false));
        assert(!title_read_single_answer(&stored, &expected, vague));
    }

    fn row(sequence: u64) {
        proof! { reveal_strlit("agt"); reveal_strlit("agent"); reveal_strlit("wks"); reveal_strlit("tree"); reveal_strlit("other"); }
        let lineage = TitleLineage { workspace: "wks", worktree: "tree" };
        let foreign_tree = title_row("agt", "agt", 1, Some(0), Some(TitleLineage { worktree: "other", ..lineage }), lineage);
        assert(foreign_tree is ForeignLineage); // checks title_row_rule with agent_titles_client::row in agent_titles::a_row_belongs_to_the_agent_and_its_creation
        let foreign_workspace = title_row("agt", "agt", 1, None, Some(TitleLineage { workspace: "other", ..lineage }), lineage);
        let repeated = title_row("agt", "agt", 2, None, Some(lineage), lineage);
        let uncreated = title_row("agt", "agt", 1, Some(0), None, lineage);
        assert(foreign_workspace is ForeignLineage && repeated is ForeignLineage && uncreated is ForeignLineage);
        let first = title_row("agt", "agt", 1, Some(0), Some(lineage), lineage);
        let second = title_row("agt", "agt", 2, Some(1), None, lineage);
        let scanned = title_row("agt", "agt", sequence, None, None, lineage);
        assert(first is Keep && second is Keep && scanned is Keep);
        let gap = title_row("agt", "agt", 3, Some(1), None, lineage);
        let foreign = title_row("agt", "agent", sequence, None, Some(lineage), lineage);
        assert(gap is OutOfSequence && foreign is OutOfSequence);
    }

    fn gate(last: u64) {
        let short = title_prefix_allowed(true, || -> (selected: bool) ensures selected { true }, 200, 200);
        assert(!short); // checks title_prefix_gate_rule with agent_titles_client::gate in agent_titles::a_prefix_read_needs_both_switches_and_a_longer_log
        let open = title_prefix_allowed(true, || -> (selected: bool) ensures selected { true }, 201, 200);
        assert(open);
        let unselected = title_prefix_allowed(true, || -> (selected: bool) ensures !selected { false }, last, 200);
        let off = title_prefix_allowed(false, || -> (selected: bool) requires false ensures selected { true }, last, 200);
        assert(!unselected && !off);
    }

    proof fn title_prefix_has_one_answer<F: FnOnce() -> bool>(
        bounded: bool, selected: F, last: u64, entries: u32, one: bool, other: bool,
    )
        requires title_prefix_single_answer(bounded, selected),
            title_prefix_gate_rule(bounded, selected, last, entries, one),
            title_prefix_gate_rule(bounded, selected, last, entries, other),
        ensures one == other,
    {
    }

    fn a_vague_prefix_selection_is_refused_only_when_asked() {
        let vague = || -> (selected: bool) ensures true { false };
        assert(vague.ensures((), true) && vague.ensures((), false));
        assert(!title_prefix_single_answer(true, vague));
        assert(title_prefix_single_answer(false, vague));
    }

    fn bytes() {
        let exact = title_prefix_bytes(10, 10, 20);
        assert(exact == Some(20usize)); // checks title_prefix_bytes_rule with agent_titles_client::bytes in agent_titles::a_prefix_counts_every_row_byte
        let excess = title_prefix_bytes(10, 11, 20);
        let overflow = title_prefix_bytes(usize::MAX, 1, usize::MAX);
        assert(excess.is_none() && overflow.is_none());
    }

    fn complete(rows: usize) {
        let observed = title_prefix_complete(rows, 200);
        assert(observed == (rows == 200)); // checks title_prefix_complete_rule with agent_titles_client::complete in agent_titles::only_a_full_prefix_is_certified
    }

    fn failure() {
        let corrupt = title_failure(StoreFailure::Corrupt);
        assert(corrupt is Corrupt); // checks title_failure_rule with agent_titles_client::failure in agent_titles::store_failures_keep_their_title_meaning
        let missing = title_failure(StoreFailure::NotFound);
        let other = title_failure(StoreFailure::Other);
        assert(missing is NotFound && other is Unavailable);
    }
}
