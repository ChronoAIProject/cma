verus! {
    pub open spec fn revive_agent_slot_rule(captured: usize, capacity: u32, available: bool) -> bool {
        available == (captured as int + 1 <= capacity as int)
    }

    pub open spec fn roster_workspace_rule(
        stored: (&str, &str),
        sandbox_id: &str,
        owner: &str,
        accepted: bool,
    ) -> bool {
        accepted == ((stored.0@, stored.1@) == (sandbox_id@, owner@))
    }

    pub open spec fn retained_page_rule<I, E>(further: Option<Result<I, E>>, complete: Result<bool, E>) -> bool {
        match further {
            None => complete == Ok::<bool, E>(true),
            Some(Ok(_)) => complete == Ok::<bool, E>(false),
            Some(Err(error)) => complete == Err::<bool, E>(error),
        }
    }

    pub open spec fn roster_step_rule(pending: bool, rows: usize, page_size: u32, step: RosterStep) -> bool {
        &&& (step is Complete) == !pending
        &&& (step is Conflict) == (pending && (rows as int) < page_size as int)
    }
}
