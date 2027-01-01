use cma_core_store::legacy_answer::rules::*;
use vstd::prelude::*;

verus! {
    fn scope(expected: AnswerScope<'_>, current: AnswerScope<'_>) {
        proof! {
            reveal_strlit("account-a");
            reveal_strlit("account-b");
        }
        let captured = AnswerScope {
            incarnation: "incarnation",
            owner: "account-a",
            worktree: "worktree",
            workspace: "workspace",
            sandbox: "sandbox",
            head: 12,
        };
        let wrong_owner = AnswerScope { owner: "account-b", head: 13, ..captured };
        let changed = answer_scope_matches(captured, wrong_owner);
        assert(!changed); // checks legacy_answer_scope_rule with legacy_answer_client::scope in legacy_answer::read_requires_the_original_custody_and_at_least_the_captured_head
        let advanced = AnswerScope { head: 13, ..captured };
        let accepted = answer_scope_matches(captured, advanced);
        assert(accepted);
        let actual = answer_scope_matches(expected, current);
        if actual {
            assert(expected.owner@ == current.owner@ && expected.incarnation@ == current.incarnation@);
            assert(expected.worktree@ == current.worktree@ && expected.workspace@ == current.workspace@);
            assert(expected.sandbox@ == current.sandbox@ && expected.head <= current.head);
        }
    }

    fn window(sequence: i128, head: i128) {
        let at_head = answer_in_window(8, 8);
        assert(!at_head); // checks legacy_answer_window_rule with legacy_answer_client::window in legacy_answer::answers_begin_at_row_two_and_end_before_head
        let first = answer_in_window(1, 8);
        assert(!first);
        let interior = answer_in_window(2, 8);
        assert(interior);
        let actual = answer_in_window(sequence, head);
        assert(actual == (sequence >= 2 && sequence < head));
    }

    fn witness(witness: WitnessFacts<'_>) {
        let digest = [b'A'; 64];
        let stored = WitnessFacts { sequence: 1, digest: &digest };
        let invalid = WitnessFacts { sequence: 0, digest: &digest };
        let result = valid_witness(invalid);
        assert(!result); // checks legacy_answer_witness_rule with legacy_answer_client::witness in legacy_answer::witness_uses_positive_sequence_and_exact_hex_grammar
        let accepted = valid_witness(stored);
        assert forall|i: int| 0 <= i < 64 implies #[trigger] digest@[i] == b'A' by {};
        assert(accepted);
        let actual = valid_witness(witness);
        assert(actual ==> witness.sequence > 0 && witness.digest@.len() == 64);
        if actual {
            assert forall|i: int| 0 <= i < witness.digest@.len()
            implies (48 <= #[trigger] witness.digest@[i] <= 57
                || 65 <= witness.digest@[i] <= 70 || 97 <= witness.digest@[i] <= 102) by {};
        }
    }

    fn replay(stored: WitnessFacts<'_>, observed: WitnessFacts<'_>) {
        let old = WitnessFacts { sequence: 1, digest: &[b'A'] };
        let other = WitnessFacts { sequence: 2, digest: &[b'A'] };
        let changed = witness_matches(old, other);
        assert(!changed); // checks legacy_answer_replay_rule with legacy_answer_client::replay in legacy_answer::witness_replay_is_case_sensitive_and_requires_the_same_row
        let accepted = witness_matches(old, old);
        assert(accepted);
        let different_case = witness_matches(old, WitnessFacts { sequence: 1, digest: &[b'a'] });
        assert(!different_case);
        let actual = witness_matches(stored, observed);
        let ghost left = stored.digest@;
        let ghost right = observed.digest@;
        if actual {
            assert(left =~= right);
            assert(stored.sequence == observed.sequence);
        }
        assert((stored.sequence == observed.sequence && left == right) ==> actual);
    }

    fn retained(proof: ProofFacts<'_>, key: &str, owner: &str, sequence: i64, head: i64) {
        proof! {
            reveal_strlit("owner-a");
            reveal_strlit("owner-b");
        }
        let digest = [b'A'; 64];
        assert forall|i: int| 0 <= i < 64 implies #[trigger] digest@[i] == b'A' by {};
        let stored = WitnessFacts { sequence: 2, digest: &digest };
        let wrong = ProofFacts { key: "key", owner: "owner-b", answer: stored, phase: PhaseFacts::Prefix { before: 2 } };
        let refused = retained_proof_matches(wrong, "key", "owner-a", 2, 6);
        assert(!refused); // checks legacy_answer_stored_proof_rule with legacy_answer_client::retained in legacy_answer::retained_proof_requires_exact_identity_and_legal_phase
        let exact = ProofFacts { key: "key", owner: "owner-a", answer: stored, phase: PhaseFacts::Prefix { before: 2 } };
        let accepted = retained_proof_matches(exact, "key", "owner-a", 2, 6);
        assert(accepted);
        let ghost retained = proof;
        let actual = retained_proof_matches(proof, key, owner, sequence, head);
        if actual {
            assert(retained.owner@ == owner@ && retained.key@ == key@ && retained.answer.sequence == sequence);
            proof! {
                match retained.phase {
                    PhaseFacts::Prefix { before } => assert(2 <= before <= sequence),
                    PhaseFacts::Suffix { start, after } => assert(start.sequence < sequence <= after <= head),
                    PhaseFacts::Ready { start, end } => assert(start.sequence < sequence < end.sequence <= head),
                }
            }
        }
    }

    fn byte_charge(bytes: usize, size: usize) {
        let first = charge_page_row(0, 4_194_305);
        assert(first == Some(4_194_305)); // checks legacy_answer_page_charge_rule with legacy_answer_client::byte_charge in legacy_answer::page_charges_raw_bytes_and_allows_only_one_oversized_first_row
        let next = charge_page_row(1, 4_194_304);
        assert(next.is_none());
        let exact = charge_page_row(1, 4_194_303);
        assert(exact == Some(4_194_304));
        let overflow = charge_page_row(1, usize::MAX);
        assert(overflow.is_none());
        let actual = charge_page_row(bytes, size);
        if let Some(charged) = actual {
            assert(charged as int == bytes as int + size as int);
            assert(bytes > 0 ==> charged <= 4_194_304);
        } else {
            assert(bytes > 0 && bytes as int + size as int > 4_194_304);
        }
    }

    fn page_scan<W>(position: ScanPosition<W>, head: i64) {
        let suffix = scan_plan(ScanPosition::Suffix { start: 17u64, after: 8 }, 9);
        assert(suffix == (ScanPlan::Suffix { start: 17, after: 8, through: 9, expected: 9 })); // checks legacy_answer_scan_plan_rule with legacy_answer_client::page_scan in legacy_answer::scan_plans_pin_direction_start_witness_and_bounds
        let refused = scan_plan(ScanPosition::Suffix { start: 17u64, after: 8 }, 8);
        assert(refused == ScanPlan::Refuse);
        let prefix = scan_plan(ScanPosition::<u64>::Prefix(8), 9);
        assert(prefix == (ScanPlan::Prefix { before: 8, expected: 7 }));
        let actual = scan_plan(position, head);
        if let ScanPlan::Suffix { start, after, through, expected } = actual {
            assert(position == (ScanPosition::Suffix { start, after }));
            assert(through == head && expected as int == after as int + 1);
        }
    }

    fn row_range(expected: i64, head: i64) {
        let outside = scan_row_in_range(0, 8);
        assert(!outside); // checks legacy_answer_scan_row_rule with legacy_answer_client::row_range in legacy_answer::scan_only_reads_positive_rows_through_the_head
        let exact = scan_row_in_range(8, 8);
        assert(exact);
        let actual = scan_row_in_range(expected, head);
        assert(actual == (0 < expected <= head));
    }

    fn step(expected: i64, head: i64, direction: ScanDirection) {
        let last = scan_advance(8, 8, ScanDirection::Ascending);
        assert(last.is_none()); // checks legacy_answer_scan_advance_rule with legacy_answer_client::step in legacy_answer::scan_step_refuses_past_the_ascending_head
        let descending = scan_advance(8, 8, ScanDirection::Descending);
        assert(descending == Some(7));
        let ascending = scan_advance(i64::MAX - 1, i64::MAX, ScanDirection::Ascending);
        assert(ascending == Some(i64::MAX));
        let actual = scan_advance(expected, head, direction);
        if let Some(next) = actual {
            assert(0 < expected <= head);
            assert(direction == ScanDirection::Ascending ==> expected < head && next as int == expected as int + 1);
            assert(direction == ScanDirection::Descending ==> next as int == expected as int - 1);
        }
    }

    fn write_guard(agent: &str, revision: i64, head: i64) {
        let ready = preparation_guard("agent-a", 6, 14);
        assert(!ready.quarantine_exists); // checks legacy_answer_write_guard_rule with legacy_answer_client::write_guard in legacy_answer::preparation_write_fences_the_exact_unquarantined_legacy_aggregate
        assert(ready.agent@ == "agent-a"@ && ready.revision == 6 && ready.head == 14 && ready.schema == 1);
        let actual = preparation_guard(agent, revision, head);
        assert(actual.agent@ == agent@ && actual.revision == revision && actual.head == head);
        assert(actual.schema == 1 && !actual.quarantine_exists);
    }

    fn write_count(matched: u64) {
        let twice = preparation_matched(2);
        assert(!twice); // checks legacy_answer_write_match_rule with legacy_answer_client::write_count in legacy_answer::preparation_write_requires_exactly_one_match
        let once = preparation_matched(1);
        assert(once);
        let missing = preparation_matched(0);
        assert(!missing);
        let actual = preparation_matched(matched);
        assert(actual == (matched == 1));
    }

    fn point(agent: &str, sequence: i64, snapshot: bool) {
        let exact = point_query("agent-a", 7, true);
        assert(exact.sequence == 7 && exact.snapshot); // checks legacy_answer_point_query_rule with legacy_answer_client::point in legacy_answer::point_query_pins_the_requested_agent_sequence_and_index
        assert(exact.agent@ == "agent-a"@ && exact.hint@ == "agent_log_sequence"@);
        let actual = point_query(agent, sequence, snapshot);
        assert(actual.agent@ == agent@ && actual.sequence == sequence && actual.snapshot == snapshot);
        assert(actual.agent_field@ == "agent_id"@ && actual.sequence_field@ == "seq"@);
    }

    fn point_scope(requested_agent: &str, requested_seq: i64, stored_agent: &str, stored_seq: i64) {
        let changed = point_lineage("agent-a", 7, "agent-a", 8);
        assert(!changed); // checks legacy_answer_point_lineage_rule with legacy_answer_client::point_scope in legacy_answer::point_lineage_refuses_another_agent_or_row
        let same = point_lineage("agent-a", 7, "agent-a", 7);
        assert(same);
        let actual = point_lineage(requested_agent, requested_seq, stored_agent, stored_seq);
        assert(actual == (requested_agent@ == stored_agent@ && requested_seq == stored_seq));
    }

    fn point_time() {
        let own = point_evidence("agent-a", 7, "agent-a", 7, Some(0));
        let foreign = point_evidence("agent-a", 7, "other", 7, Some(0));
        let stale = point_evidence("agent-a", 7, "agent-a", 6, Some(0));
        assert(own && !foreign && !stale);
        let undated = point_evidence("agent-a", 7, "agent-a", 7, None);
        assert(!undated); // checks legacy_answer_point_evidence_rule with legacy_answer_client::point_time in legacy_answer::point_lineage_refuses_another_agent_or_row
    }

    fn coordinate(value: u64) {
        let maximum = signed_coordinate(i64::MAX as u64);
        assert(maximum == Some(i64::MAX)); // checks legacy_answer_coordinate_rule with legacy_answer_client::coordinate in legacy_answer::signed_coordinates_have_an_inclusive_mongodb_limit
        let excess = signed_coordinate(i64::MAX as u64 + 1);
        assert(excess.is_none());
        let actual = signed_coordinate(value);
        assert(actual.is_none() <==> value as int > i64::MAX as int);
        if let Some(result) = actual {
            assert(result as int == value as int);
        }
    }

    fn receipt_bound(end: i64, head: i64) {
        let beyond = ready_bound(8, 7);
        assert(!beyond); // checks legacy_answer_ready_bound_rule with legacy_answer_client::receipt_bound in legacy_answer::ready_receipt_cannot_cross_the_captured_head
        let at = ready_bound(8, 8);
        assert(at);
        let actual = ready_bound(end, head);
        assert(actual == (end <= head));
    }

    fn status(ready: bool) {
        let incomplete = preparation_status(false);
        assert(incomplete@ == "preparing"@); // checks legacy_answer_preparation_status_rule with legacy_answer_client::status in legacy_answer::preparation_status_distinguishes_saved_incomplete_and_ready_proofs
        let saved = preparation_status(true);
        assert(saved@ == "ready"@);
        let actual = preparation_status(ready);
        assert((actual@ == "ready"@) <==> ready);
        assert((actual@ == "preparing"@) <==> !ready);
    }

    fn dispatch(phase: &Phase<i64>) {
        let retained = Phase::Ready { start: 7i64, end: 11i64 };
        let (endpoints, state) = preparation_dispatch(&retained);
        assert(endpoints == Some((&7i64, &11i64))); // checks legacy_answer_preparation_dispatch_rule with legacy_answer_client::dispatch in legacy_answer::dispatch_reuses_only_the_ready_endpoints_in_order
        assert(state@ == "ready"@);
        let unfinished = Phase::Suffix { start: 7i64, after: 10 };
        let (endpoints, state) = preparation_dispatch(&unfinished);
        assert(endpoints.is_none() && state@ == "preparing"@);
        let (endpoints, state) = preparation_dispatch(phase);
        proof! {
            match phase {
                Phase::Ready { start, end } => {
                    assert(endpoints == Some((start, end)) && state@ == "ready"@);
                }
                Phase::Prefix { .. } | Phase::Suffix { .. } => {
                    assert(endpoints.is_none() && state@ == "preparing"@);
                }
            }
        }
    }

    fn query(phase: &Phase<Witness>, head: i64) {
        proof! {
            reveal_strlit("$lt");
            reveal_strlit("$lte");
        }
        let prefix = Phase::Prefix { before: 9 };
        let prefix_read = scan_query(&prefix, 15);
        assert(prefix_read.is_some() && prefix_read.unwrap().order == -1); // checks legacy_answer_scan_query_rule with legacy_answer_client::query in legacy_answer::scan_query_keeps_bson_operator_order_and_witness
        assert(prefix_read.unwrap().first_field@ == "$lt"@ && prefix_read.unwrap().first_bound == 9);
        let suffix = Phase::Suffix { start: Witness { seq: 7, digest: String::new() }, after: 10 };
        let suffix_read = scan_query(&suffix, 12);
        assert(suffix_read.is_some() && suffix_read.unwrap().second_field@ == "$lte"@);
        let exhausted = scan_query(&suffix, 10);
        assert(exhausted.is_none());
        let observed = scan_query(phase, head);
        assert(match phase {
            Phase::Prefix { before } => observed.is_some() <==> *before >= 2,
            Phase::Suffix { start, after } => observed.is_some() <==> *after < head,
            Phase::Ready { .. } => observed.is_none(),
        });
        if let Some(read) = observed {
            assert(match phase {
                Phase::Suffix { start, .. } => read.verify_start == Some(start) && read.second_bound == head,
                _ => read.verify_start.is_none(),
            });
        }
    }

    fn transition(start: Witness, answer: i64, expected: i64) {
        let prefix = scan_transition(Phase::Prefix { before: 11 }, 8, 8, AnswerEvent::TurnStarted(8), 11);
        assert(match prefix { PhaseStep::ReadStart { after } => after == 11, _ => false }); // checks legacy_answer_scan_transition_rule with legacy_answer_client::transition in legacy_answer::scan_transition_retains_the_answer_and_start_witness
        let wrong = scan_transition(Phase::Prefix { before: 11 }, 8, 8, AnswerEvent::TurnStarted(7), 11);
        assert(wrong is Refuse);
        let ghost saved = start;
        let step = scan_transition(Phase::Suffix { start, after: 9 }, expected, 10, AnswerEvent::Other, answer);
        assert(match step {
            PhaseStep::Continue(Phase::Suffix { start, after }) => start == saved && after == expected,
            _ => false,
        });
    }

    fn action(scan: AnswerScan, sequence: u64, event: AnswerEvent) {
        let forged = scan_action(AnswerScan::Prefix, 7, AnswerEvent::TurnStarted(6));
        assert(forged == ScanAction::Refuse); // checks legacy_answer_scan_action_rule with legacy_answer_client::action in legacy_answer::scan_preserves_exact_turn_endpoints_and_boundary_precedence
        let start = scan_action(AnswerScan::Prefix, 7, AnswerEvent::TurnStarted(7));
        assert(start == ScanAction::FoundStart);
        let end = scan_action(AnswerScan::Suffix { turn: 7 }, 9, AnswerEvent::TurnCompleted(7));
        assert(end == ScanAction::FoundEnd);
        let actual = scan_action(scan, sequence, event);
        assert((actual == ScanAction::FoundStart) <==> scan == AnswerScan::Prefix && event == AnswerEvent::TurnStarted(sequence));
        if let AnswerScan::Suffix { turn } = scan {
            assert((actual == ScanAction::FoundEnd) <==> event == AnswerEvent::TurnCompleted(turn));
            assert(event == AnswerEvent::Message ==> actual == ScanAction::Refuse);
        }
    }

    fn endpoints(start: u64, first: AnswerEvent, last: AnswerEvent) {
        let wrong = endpoints_match(7, AnswerEvent::TurnStarted(7), AnswerEvent::TurnCompleted(8));
        assert(!wrong); // checks legacy_answer_endpoints_rule with legacy_answer_client::endpoints in legacy_answer::ready_receipt_requires_both_exact_turn_declarations
        let valid = endpoints_match(7, AnswerEvent::TurnStarted(7), AnswerEvent::TurnCompleted(7));
        assert(valid);
        let actual = endpoints_match(start, first, last);
        assert(actual <==> first == AnswerEvent::TurnStarted(start) && last == AnswerEvent::TurnCompleted(start));
    }

    fn content(value: Option<&str>) {
        let missing = nonblank_message(None);
        assert(missing.is_none()); // checks legacy_answer_content_rule with legacy_answer_client::content in legacy_answer::answer_content_preserves_original_nonblank_unicode
        let blank = nonblank_message(Some(""));
        proof! { reveal_strlit(""); }
        assert(blank.is_none());
        let actual = nonblank_message(value);
        assert(actual.is_some() ==> value.is_some() && actual == value);
        if let Some(original) = value {
            assert(actual.is_some() <==> exists|i: int|
                0 <= i < original@.len() && !(#[trigger] original@[i]).is_whitespace());
        }
    }

    fn current<Row>(row: Option<(Row, bool)>) {
        let quarantined = current_row(Some((17u64, true)));
        assert(quarantined == CurrentRow::Quarantined); // checks legacy_answer_current_row_rule with legacy_answer_client::current in legacy_answer::aggregate_quarantine_precedes_format_and_preserves_the_original_row
        let current = current_row(Some((17u64, false)));
        assert(current == CurrentRow::CheckFormat(17));
        let absent = current_row::<u64>(None);
        assert(absent == CurrentRow::Missing);
        let actual = current_row(row);
        if let CurrentRow::CheckFormat(found) = actual {
            assert(row == Some((found, false)));
        }
    }

    fn format<F, E>(observed: Result<Option<F>, E>) {
        let advanced = current_format::<u64, u8>(Ok(Some(17)));
        assert(advanced == CurrentFormat::Advanced); // checks legacy_answer_current_format_rule with legacy_answer_client::format in legacy_answer::only_the_confirmed_legacy_format_allows_agent_decode
        let decode = current_format::<u64, u8>(Ok(None));
        assert(decode == CurrentFormat::Decode);
        let invalid = current_format::<u64, u8>(Err(9));
        assert(invalid == CurrentFormat::Invalid(9));
        let actual = current_format(observed);
        assert(actual is Decode <==> observed == Ok(None));
        if let CurrentFormat::Invalid(error) = actual {
            assert(observed == Err(error));
        }
    }

    fn read_order(start: i64, answer: i64, terminal: i64) {
        let points = receipt_points(4, 17, 34);
        assert(points@[1] == 17); // checks legacy_answer_receipt_points_rule with legacy_answer_client::read_order in legacy_answer::receipt_reads_start_answer_then_terminal_on_one_session
        assert(points@[0] == 4 && points@[2] == 34);
        let actual = receipt_points(start, answer, terminal);
        assert(actual@[0] == start && actual@[1] == answer && actual@[2] == terminal);
    }

    fn erasure_gate<E>(observed: Result<bool, E>) {
        let erasing = account_gate::<i64>(Ok(true));
        assert(erasing == AccountReadiness::Erasing); // checks legacy_answer_account_gate_rule with legacy_answer_client::erasure_gate in legacy_answer::erasure_gate_preserves_the_driver_error_and_refuses_unknown_authority
        let clear = account_gate::<i64>(Ok(false));
        assert(clear == AccountReadiness::Proceed);
        let unavailable = account_gate(Err(17i64));
        assert(unavailable == AccountReadiness::Unavailable(17));
        let actual = account_gate(observed);
        assert((actual is Proceed) <==> observed == Ok(false));
        if let AccountReadiness::Unavailable(error) = actual {
            assert(observed == Err(error));
        }
    }

    fn exact_key_parts(incarnation: &str, sequence: i64) {
        use cma_core_store::legacy_answer::rules::legacy_answer_key_parts;
        let literal = legacy_answer_key_parts("original", 41);
        assert(literal.1 == 41); // checks legacy_answer_key_parts_rule with legacy_answer_client::exact_key_parts in legacy_answer::proof_key_keeps_original_incarnation_and_signed_sequence
        assert(literal.0@ == "original"@);
        let exact = legacy_answer_key_parts(incarnation, sequence);
        assert(exact.0@ == incarnation@ && exact.1 == sequence);
    }
}
