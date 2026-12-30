verus! {
    pub open spec fn reconcile_scan_rule(count: usize, maximum: usize, result: HeadScan) -> bool {
        match result {
            HeadScan::Empty => count == 0,
            HeadScan::Read => 1 <= count <= maximum,
            HeadScan::TooMany => count > maximum,
        }
    }

    pub open spec fn reconcile_identity_rule(
        id: &str, observed: Option<i64>, expected: i64, result: Option<&str>,
    ) -> bool {
        let eligible = id@.len() > 0 && observed == Some(expected);
        match result {
            Some(chosen) => eligible && chosen == id,
            None => !eligible,
        }
    }

    pub open spec fn reconcile_coordinate_rule(value: Option<i64>, result: Option<u64>) -> bool {
        match result {
            Some(sequence) => value.is_some() && sequence as int == value.unwrap() as int,
            None => value.is_none() || value.unwrap() < 0,
        }
    }

    pub open spec fn reconcile_optional_coordinate_rule(
        value: StoredCoordinate, result: Option<Option<u64>>,
    ) -> bool {
        match result {
            Some(None) => matches!(value, StoredCoordinate::Absent),
            Some(Some(sequence)) => match value {
                StoredCoordinate::Integer(raw) => sequence as int == raw as int,
                _ => false,
            },
            None => match value {
                StoredCoordinate::Integer(raw) => raw < 0,
                StoredCoordinate::Invalid => true,
                StoredCoordinate::Absent => false,
            },
        }
    }

    pub open spec fn reconcile_parent_rule(
        parent: &str, stored_parent: Option<&str>, observed_shard: Option<u64>,
        expected_shard: u64, result: Option<&str>,
    ) -> bool {
        let corroborated = parent@.len() > 0 && stored_parent.is_some() && stored_parent.unwrap()@ == parent@
            && observed_shard == Some(expected_shard);
        match result {
            Some(selected) => corroborated && selected == parent,
            None => !corroborated,
        }
    }

    pub open spec fn reconcile_approval_rule(working: bool, approval: ApprovalField) -> bool {
        match approval {
            ApprovalField::Absent => working,
            ApprovalField::Present | ApprovalField::Invalid => false,
        }
    }
}
