use crate::{
    measured_completeness_rules::optional_measured_text_rule,
    measured_prepare_rules::{measured_bridge_resource_match_rule, measured_prepare_elapsed},
};
verus! {
pub open spec fn measured_publication_same_head_rule(
    current: Option<MeasuredPublicationHead<'_>>,
    expected: Option<MeasuredPublicationHead<'_>>,
    same: bool,
) -> bool {
    same == match (current, expected) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            &&& a.revision == b.revision
            &&& a.fact_id@ == b.fact_id@
            &&& a.event_id@ == b.event_id@
            &&& a.digest@ == b.digest@
            &&& a.evidence_id@ == b.evidence_id@
            &&& a.input_digest@ == b.input_digest@
            &&& measured_bridge_resource_match_rule(a.resource, b.resource, false, true)
            &&& measured_bridge_resource_match_rule(a.resource, b.resource, true, true)
        }
        _ => false,
    }
}

pub open spec fn measured_publication_plan_rule(
    current: Option<MeasuredPublicationHead<'_>>,
    expected: Option<MeasuredPublicationHead<'_>>,
    proposed: Option<&str>,
    hold: Option<&str>,
    advance: bool,
    plan: Option<MeasuredPublicationPlan>,
) -> bool {
    let unchanged = current matches Some(head) && proposed matches Some(bytes) && head.input_digest@ == bytes@;
    &&& plan.is_some() == measured_publication_same_head_rule(current, expected, true)
    &&& (plan matches Some(plan) ==> {
        &&& (plan.write is Hold) == hold.is_some()
        &&& (plan.write is Fact) == (hold.is_none() && !unchanged)
        &&& (plan.write is Unchanged) == (hold.is_none() && unchanged)
        &&& !plan.retain_manifest == (unchanged && hold.is_none() && advance)
        &&& plan.stage_hold == (hold.is_some() && advance)
    })
}

pub open spec fn measured_publication_same_stream_rule(
    input: &MeasuredPublicationStream<'_>, lease: &MeasuredPublicationStream<'_>, same: bool,
) -> bool {
    let identity = |value: &MeasuredPublicationStream<'_>| {
        (value.id@, value.source@, value.epoch@, value.namespace@,
            value.owner@, value.issuer@, value.sandbox@)
    };
    let progress = |value: &MeasuredPublicationStream<'_>| {
        (value.capture, value.tracking, value.next, value.replay, value.replay_turn, value.sequence)
    };
    same == (identity(input) == identity(lease) && progress(input) == progress(lease)
        && optional_measured_text_rule(input.previous, lease.previous, true))
}

pub open spec fn measured_publication_positions_rule(
    current: MeasuredPublicationPositions, minute: u64, capture: u64, now: u64,
    replay: bool, advance: bool, updated: MeasuredPublicationPositions,
) -> bool {
    let end = minute as int + 60;
    let automatic = measured_prepare_elapsed(now, 2_592_000) / 60 * 60;
    let floor = if capture as int >= automatic { capture as int } else { automatic };
    if !advance {
        updated == current
    } else if replay {
        &&& updated.next == current.next
        &&& !updated.replay_turn
        &&& (end < current.next ==> updated.replay as int == end)
        &&& (end >= current.next ==> updated.replay <= current.next && updated.replay <= floor
            && (updated.replay == current.next || updated.replay == floor))
    } else {
        &&& updated.next == end
        &&& updated.replay == current.replay
        &&& updated.replay_turn == (current.replay < end)
    }
}

pub open spec fn measured_publication_completeness_rule(
    write: MeasuredPublicationWrite, enabled: bool, route: MeasuredCompletenessRoute,
) -> bool {
    &&& (route is Skip) == (write is Hold)
    &&& (route is Stage) == (!(write is Hold) && enabled)
    &&& (route is ReadRetained) == (!(write is Hold) && !enabled)
}

pub open spec fn measured_publication_manifest_matches(
    stored: &MeasuredStoredManifest<'_>, expected: &MeasuredManifestRecord<'_>,
) -> bool {
    stored.fields == 9 && stored.version == Some(1) && stored.part == Some(0)
        && optional_measured_text_rule(stored.id, Some(expected.id), true)
        && optional_measured_text_rule(stored.stream, Some(expected.stream), true)
        && optional_measured_text_rule(stored.owner, Some(expected.owner), true)
        && optional_measured_text_rule(stored.sandbox, Some(expected.sandbox), true)
        && optional_measured_text_rule(stored.source, Some(expected.digest), true)
        && optional_measured_text_rule(stored.digest, Some(expected.digest), true)
        && (stored.bytes matches Some(bytes) && bytes@ == expected.bytes@)
}

pub open spec fn measured_publication_retention_rule(
    stored: Option<&MeasuredStoredManifest<'_>>, expected: &MeasuredManifestRecord<'_>,
    decision: MeasuredRetention,
) -> bool {
    let same = stored matches Some(old) && measured_publication_manifest_matches(old, expected);
    &&& (decision is Insert) == stored.is_none()
    &&& (decision is Retain) == same
    &&& (decision is Refuse) == (stored.is_some() && !same)
}

pub open spec fn measured_publication_append_rule(
    previous: u64, event_id: Option<&str>, fields: Result<(&str, i64), MeasuredAppendError>,
) -> bool {
    let sequence = previous as int + 1;
    match fields {
        Err(MeasuredAppendError::EventId) => event_id.is_none(),
        Err(MeasuredAppendError::Sequence) => event_id.is_some() && sequence > i64::MAX as int,
        Ok((id, reported)) => event_id == Some(id) && reported as int == sequence,
    }
}

pub open spec fn measured_publication_opening_rule(
    write: MeasuredPublicationWrite, sequence: u64, open: bool,
) -> bool {
    open == ((write is Fact) && sequence == 0)
}

}
