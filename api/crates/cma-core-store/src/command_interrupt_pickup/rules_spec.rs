verus! {
    pub open spec fn pickup_scope_rule(owner_count: Option<usize>, result: bool) -> bool {
        !result <==> owner_count == Some(0usize)
    }

    pub open spec fn pickup_cursor_rule(already_scanned: usize, limit: u16, result: bool) -> bool {
        result <==> already_scanned as int + 1 == limit as int
    }

    pub open spec fn pickup_evidence_rule<C, L>(command: Option<C>, lane: Option<L>, result: Option<(C, L)>) -> bool {
        match result {
            Some((checked, current)) => command == Some(checked) && lane == Some(current),
            None => command.is_none() || lane.is_none(),
        }
    }
}
