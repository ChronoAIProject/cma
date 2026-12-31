verus! {
    pub open spec fn pickup_has_scope(owners: Option<usize>, query: bool) -> bool {
        query == (owners.is_none() || (owners matches Some(count) && count > 0))
    }

    pub open spec fn pickup_cursor_row(emitted: usize, limit: u16, writes: bool) -> bool {
        writes == (1 + emitted as int == limit as int)
    }

    pub open spec fn pickup_query_plan<Scope, Cursor>(
        owners: Option<Scope>, after: Option<Cursor>, limit: u16, now: &str,
        result: PendingQuery<'_, Scope, Cursor>,
    ) -> bool {
        &&& result.owners == owners
        &&& result.after == after
        &&& result.limit as int == limit as int
        &&& result.queue_live_after@ == now@
        &&& result.lease_expired_at@ == now@
    }
}
