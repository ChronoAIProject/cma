verus! {
    pub open spec fn invalid_lane_counters_rule(last: Option<i64>, next: Option<i64>) -> bool {
        last.unwrap_or(1) <= 0 || next.unwrap_or(1) <= 0
    }

    pub open spec fn lane_counters_rule(
        last: i64, next: Option<i64>, result: Option<(u64, u64)>,
    ) -> bool {
        match result {
            Some((order, fence)) => 1 <= order && order as int == last as int
                && 1 <= fence && fence as int == next.unwrap_or(1) as int,
            None => last <= 0 || next.unwrap_or(1) <= 0,
        }
    }

    pub open spec fn lane_encoding_rule(
        last: u64, next: u64, result: Option<(i64, i64)>,
    ) -> bool {
        match result {
            Some((order, fence)) => order as int == last as int && fence as int == next as int,
            None => last as int > i64::MAX as int || next as int > i64::MAX as int,
        }
    }

    pub open spec fn lane_header_rule(
        stored_id: Option<&str>, agent_id: &str, stored_version: Option<i64>, version: i64,
    ) -> bool {
        stored_id.is_some() && stored_id.unwrap()@ == agent_id@ && stored_version == Some(version)
    }

    pub open spec fn lane_lease_rule(lease: LaneLeaseFacts, agent_id: &str, next_fence: u64) -> bool {
        lease.retained_agent_id@ == agent_id@ && 1 <= lease.fence < next_fence && lease.expiry_valid
    }

    pub open spec fn destructive_settlement_rule(
        requested: &str, lease: SettlementLease, status: Option<SettlementStatus>,
        result: SettlementVerdict,
    ) -> bool {
        let suitable = match (lease, status) {
            (SettlementLease::Current { stored_op_id, kind }, Some(state)) =>
                requested@.len() > 0 && requested@ == stored_op_id@ && match kind {
                    DestructiveKind::Stop =>
                        matches!(state, SettlementStatus::Stopping | SettlementStatus::Stopped),
                    DestructiveKind::Delete =>
                        matches!(state, SettlementStatus::Deleting | SettlementStatus::Deleted),
                    DestructiveKind::Other => false,
                },
            _ => false,
        };
        let unreadable = matches!(lease, SettlementLease::Malformed)
            || (matches!(lease, SettlementLease::Current { .. }) && status.is_none());
        match result {
            SettlementVerdict::Allowed => suitable,
            SettlementVerdict::Corrupt => unreadable,
            SettlementVerdict::Stale => !suitable && !unreadable,
        }
    }
}
