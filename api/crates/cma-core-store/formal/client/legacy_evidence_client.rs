use cma_core_store::agent_commands::legacy_evidence::rules::{
    damage_blocks, entry_contradicts, evidence_failure, fold_outcome, fold_step, prefix_step, suffix_continues,
    Delivery, DeliveryState, DispatchPlace, EvidenceEntry, EvidenceFailure, FoldOutcome, FoldStep, LogFailure, PrefixStep,
    PublishedLog, SentDispatch, TurnStart,
};
use vstd::prelude::*;

verus! {
    pub fn only_a_later_message_skips_a_proven_prefix(message: bool, first_message: bool, turn: u64, last_seq: u64, segmented: bool, same_agent: bool) {
        let place = DispatchPlace { message, first_message, operation: 7, turn, last_seq };
        let skips = message && !first_message && turn == 8 && last_seq >= 7;
        let published = prefix_step(place, Some(PublishedLog { segmented, same_agent }), None);
        let asked = prefix_step(place, None, None);
        let proven = prefix_step(place, None, Some(true));
        let refused = prefix_step(place, None, Some(false));
        let last = prefix_step(DispatchPlace { message: true, first_message: false, operation: u64::MAX, turn: 0, last_seq: u64::MAX }, None, Some(true));
        assert((published == PrefixStep::Suffix) == (skips && !segmented && same_agent) && (published == PrefixStep::Prove) == (skips && (segmented || !same_agent)) && (asked == PrefixStep::Prove) == skips && asked != PrefixStep::Suffix && (proven == PrefixStep::Suffix) == skips && refused == PrefixStep::Whole && last == PrefixStep::Whole); // checks log_prefix_rule with legacy_evidence_client::only_a_later_message_skips_a_proven_prefix in legacy_evidence::only_a_later_message_skips_a_proven_prefix
    }

    pub fn an_entry_at_the_dispatch_or_turn_must_be_its_own(sequence: u64, operation: u64, turn: u64, state: DeliveryState) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let message = SentDispatch { operation: 7, turn: 8, fenced_at: "a", kind: "a", origin: Some("a") };
        let control = SentDispatch { operation: 7, turn: 8, fenced_at: "a", kind: "a", origin: None };
        let fence = EvidenceEntry { sequence, appended_at: "a", delivery: Some(Delivery { operation, kind: "a", state }), turn_start: None };
        let start = EvidenceEntry { sequence, appended_at: "b", delivery: None, turn_start: Some(TurnStart { turn, origin: Some("a") }) };
        let fenced = entry_contradicts(fence, message);
        let started = entry_contradicts(start, message);
        let controlled = entry_contradicts(start, control);
        let late = entry_contradicts(EvidenceEntry { sequence: 7, appended_at: "b", delivery: Some(Delivery { operation: 7, kind: "a", state: DeliveryState::DispatchFenced }), turn_start: None }, message);
        let other_kind = entry_contradicts(EvidenceEntry { sequence: 7, appended_at: "a", delivery: Some(Delivery { operation: 7, kind: "b", state: DeliveryState::DispatchFenced }), turn_start: None }, message);
        let other_origin = entry_contradicts(EvidenceEntry { sequence: 8, appended_at: "a", delivery: None, turn_start: Some(TurnStart { turn: 8, origin: Some("b") }) }, message);
        let no_origin = entry_contradicts(EvidenceEntry { sequence: 8, appended_at: "a", delivery: None, turn_start: Some(TurnStart { turn: 8, origin: None }) }, message);
        assert(fenced == ((sequence == 7 && !(operation == 7 && state is DispatchFenced)) || sequence == 8) && started == (sequence == 7 || (sequence == 8 && turn != 8)) && controlled == (sequence == 7) && late && other_kind && other_origin && no_origin); // checks dispatch_contradiction_rule with legacy_evidence_client::an_entry_at_the_dispatch_or_turn_must_be_its_own in legacy_evidence::an_entry_at_the_dispatch_or_turn_must_be_its_own
    }

    pub fn the_first_contradiction_ends_the_fold(unusable: bool, contradicts: bool) {
        let ended = fold_step(true, unusable, contradicts);
        let found = fold_step(false, unusable, true);
        let unread = fold_step(false, true, false);
        let folded = fold_step(false, false, false);
        assert(ended == FoldStep::Skip && found == FoldStep::Contradict && unread == FoldStep::Skip && folded == FoldStep::Observe); // checks evidence_fold_step_rule with legacy_evidence_client::the_first_contradiction_ends_the_fold in legacy_evidence::the_first_contradiction_ends_the_fold
    }

    pub fn a_contradiction_is_reported_before_an_unusable_entry(sequence: u64, unusable: bool) {
        let contradiction = fold_outcome(Some(sequence), unusable);
        let unreadable = fold_outcome(None, true);
        let evidence = fold_outcome(None, false);
        assert(contradiction == FoldOutcome::Contradiction(sequence) && unreadable == FoldOutcome::Unreadable && evidence == FoldOutcome::Evidence); // checks evidence_fold_outcome_rule with legacy_evidence_client::a_contradiction_is_reported_before_an_unusable_entry in legacy_evidence::a_contradiction_is_reported_before_an_unusable_entry
    }

    pub fn a_suffix_fills_its_interval(expected: u64, found: u64) {
        let next = suffix_continues(Some(expected), Some(found));
        let extra = suffix_continues(None, Some(found));
        let early = suffix_continues(Some(expected), None);
        let end = suffix_continues(None, None);
        assert(next == (expected == found) && !extra && !early && end); // checks log_suffix_rule with legacy_evidence_client::a_suffix_fills_its_interval in legacy_evidence::a_suffix_fills_its_interval
    }

    pub fn a_gap_is_missing_history_only_in_a_whole_log(whole_log: bool) {
        let capacity = evidence_failure(LogFailure::Capacity, whole_log);
        let missing = evidence_failure(LogFailure::NotFound, whole_log);
        let gap = evidence_failure(LogFailure::Gap, true);
        let moved = evidence_failure(LogFailure::Gap, false);
        let conflict = evidence_failure(LogFailure::Conflict, whole_log);
        let corrupt = evidence_failure(LogFailure::Corrupt, whole_log);
        let other = evidence_failure(LogFailure::Other, whole_log);
        assert(capacity == EvidenceFailure::CapacityBlock && missing == EvidenceFailure::MissingBlock && gap == EvidenceFailure::MissingBlock && moved == EvidenceFailure::Conflict && conflict == EvidenceFailure::Conflict && corrupt == EvidenceFailure::UnreadableBlock && other == EvidenceFailure::Unavailable); // checks evidence_failure_rule with legacy_evidence_client::a_gap_is_missing_history_only_in_a_whole_log in legacy_evidence::a_gap_is_missing_history_only_in_a_whole_log
    }

    pub fn only_damage_blocks_the_command(corrupt: bool) {
        let blocks = damage_blocks(corrupt);
        assert(blocks == corrupt); // checks damaged_evidence_rule with legacy_evidence_client::only_damage_blocks_the_command in legacy_evidence::only_damage_blocks_the_command
    }
}
