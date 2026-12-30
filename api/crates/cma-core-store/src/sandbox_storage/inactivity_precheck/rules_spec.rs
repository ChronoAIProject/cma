verus! {
    pub open spec fn unpinned_pause_rule(revision: Option<u64>, check: bool) -> bool {
        check == (revision is None)
    }

    pub open spec fn fast_ineligible_rule(
        requested: &str, revision: Option<u64>, honours_keep_alive: bool,
        row: PauseSnapshot, refuse: bool,
    ) -> bool {
        let valid_maintenance = (row.last_seq matches Some(seq) && seq >= 0)
            && ((row.desktop_fence is Absent)
                || (row.desktop_fence matches DesktopFence::Integer(fence) && fence >= 0));
        let keep_alive = (row.status is Active) && honours_keep_alive
            && row.always_on == Some(true);
        refuse == ((revision is None) && row.sandbox_id@ == requested@
            && (keep_alive || ((row.status is Other) && valid_maintenance)))
    }
}
