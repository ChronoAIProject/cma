verus! {
    pub open spec fn queued_edit_fingerprint_rule(expected: ExpectedFingerprint, saved: RetainedFingerprint) -> bool {
        expected.0@ == saved.0@
    }

    pub open spec fn queued_edit_observation_rule<T, R>(
        current: Option<T>, retained: Option<R>, result: Observation<T, R>,
    ) -> bool {
        match result {
            Observation::Stale => current.is_none(),
            Observation::Fresh(live) => current == Some(live) && retained.is_none(),
            Observation::Replay(live, saved) => current == Some(live) && retained == Some(saved),
        }
    }

    pub open spec fn queued_edit_revision_rule(expected: u64, source: u64) -> bool {
        !(source <= expected)
    }

    pub open spec fn queued_edit_lane_rule(last: u64, source_order: u64) -> bool {
        !(last < source_order)
    }

    pub open spec fn queued_edit_next_rule(last: u64, result: Option<u64>) -> bool {
        match result {
            None => i64::MAX as int <= last as int,
            Some(value) => value as int == last as int + 1 && value as int <= i64::MAX as int,
        }
    }

    pub open spec fn queued_edit_write_rule<T>(
        audit: Option<T>, result: (QueuedWrite<T>, QueuedWrite<T>, Option<QueuedWrite<T>>, QueuedWrite<T>),
    ) -> bool {
        &&& result.0 == QueuedWrite::Resources
        &&& result.1 == QueuedWrite::SourceAndLane
        &&& result.3 == QueuedWrite::Receipt
        &&& match result.2 {
            None => audit.is_none(),
            Some(QueuedWrite::Audit(value)) => audit == Some(value),
            _ => false,
        }
    }
}
