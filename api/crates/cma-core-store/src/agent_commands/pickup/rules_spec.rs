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

    pub open spec fn pickup_checked_pair<Command, CommandError, Lane, LaneError>(
        command: Result<Command, CommandError>, lane: Option<Result<Lane, LaneError>>,
        result: Option<(Command, Lane)>,
    ) -> bool {
        &&& result.is_some() <==> (command.is_ok() && (lane matches Some(Ok(_))))
        &&& if let Some((kept_command, kept_lane)) = result {
            command == Ok(kept_command) && lane == Some(Ok(kept_lane))
        } else {
            true
        }
    }

    pub open spec fn pending_interrupt_rows_rule(pending: PendingInterrupts) -> bool {
        &&& pending.status.0@ == "status"@ && pending.status.1@ == "queued"@
        &&& pending.command.0@ == "record.receipt.envelope.command.type"@
        &&& pending.command.1@ == "interrupt"@
    }
}
