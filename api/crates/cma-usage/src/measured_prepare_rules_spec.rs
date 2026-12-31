use crate::measured_completeness_rules::optional_measured_text_rule;

verus! {
pub open spec fn measured_prepare_elapsed(now: u64, lookback: u64) -> int {
    if now < lookback { 0 } else { now as int - lookback as int }
}

pub open spec fn measured_prepare_boundary_rule(now: u64, lookback: u64, boundary: u64) -> bool {
    let elapsed = measured_prepare_elapsed(now, lookback);
    boundary as int % 60 == 0 && boundary as int <= elapsed < boundary as int + 60
}

pub open spec fn measured_prepare_minute_rule(
    now: u64, capture_start: u64, next_minute: u64, replay_minute: u64, replay_turn: bool,
    selected: Option<MeasuredPrepareMinute>,
) -> bool {
    let closed_before = measured_prepare_elapsed(now, 120) / 60 * 60;
    let age_floor = measured_prepare_elapsed(now, 2_592_000) / 60 * 60;
    let replay_floor = if age_floor >= capture_start { age_floor } else { capture_start as int };
    let replay_at = if replay_floor >= replay_minute { replay_floor } else { replay_minute as int };
    let replay_available = replay_at < next_minute && (replay_turn || next_minute >= closed_before);
    let wanted = if replay_available { replay_at } else { next_minute as int };
    match selected {
        None => wanted >= closed_before,
        Some(read) => read.minute as int == wanted && wanted < closed_before && read.replay == replay_available,
    }
}

pub open spec fn measured_prepare_binding_header_rule(
    stored: &MeasuredStoredBinding<'_>,
    decoded: &MeasuredDecodedBinding<'_>,
    accepted: bool,
) -> bool {
    accepted == (
        optional_measured_text_rule(stored.id, Some(decoded.id), true)
        && decoded.revision <= i64::MAX as u64
        && stored.revision == Some(decoded.revision as i64)
        && optional_measured_text_rule(stored.physical_key, Some(decoded.physical_key), true)
    )
}

pub open spec fn measured_prepare_runtime_merge_rule(
    existing: (Option<&str>, Option<u64>), incoming: (Option<&str>, Option<u64>),
    plan: MeasuredResourceMerge,
) -> bool {
    let same_id = optional_measured_text_rule(existing.0, incoming.0, true);
    let conflict = existing.0.is_some() && !(same_id && existing.1 == incoming.1);
    let expected = if conflict {
        Some("mixed_runtime_incarnations")
    } else if incoming.0.is_none() || incoming.1.is_none() {
        Some("logical_runtime_missing")
    } else {
        None
    };
    plan.use_incoming == !conflict && optional_measured_text_rule(plan.hold, expected, true)
}

pub open spec fn measured_prepare_home_merge_rule(
    existing: (Option<&str>, Option<&str>), incoming: (Option<&str>, Option<&str>),
    plan: MeasuredResourceMerge,
) -> bool {
    let same_id = optional_measured_text_rule(existing.0, incoming.0, true);
    let same_generation = optional_measured_text_rule(existing.1, incoming.1, true);
    let conflict = existing.0.is_some() && !(same_id && same_generation);
    let expected = if conflict {
        Some("mixed_home_incarnations")
    } else if incoming.0.is_none() || incoming.1.is_none() {
        Some("logical_home_missing")
    } else {
        None
    };
    plan.use_incoming == !conflict && optional_measured_text_rule(plan.hold, expected, true)
}

}
