verus! {
    pub open spec fn billable_command_rule(work: Work, billable: bool) -> bool {
        !billable <==> work is Interrupt || work == Work::Answer(Decision::Abort)
    }

    pub open spec fn pays_for(held: Option<Paid<'_>>, saved: Option<Saved<'_>>) -> bool {
        (held matches Some(held) && (saved matches Some(saved) && held.command@ == saved.command@
            && (saved.response matches Some(response) && response@ == held.response@)))
    }

    pub open spec fn hold_refused_rule(end: StoreEnd, held: Option<Paid<'_>>, saved: Option<Saved<'_>>, refused: bool) -> bool {
        refused <==> match end {
            StoreEnd::Created | StoreEnd::Undecided | StoreEnd::Unavailable => false,
            StoreEnd::Existing => !pays_for(held, saved),
            StoreEnd::KnownAborted | StoreEnd::Conflict | StoreEnd::Refused => true,
        }
    }

    pub open spec fn reservation_route_rule(launch: bool, fence: Option<u64>, append: bool, route: Route) -> bool {
        match route {
            Route::Launch => launch,
            Route::Fenced(at) => !launch && fence == Some(at),
            Route::Append => !launch && fence is None && append,
            Route::Ordinary => !launch && fence is None && !append,
        }
    }

    pub open spec fn keeps_outer_answer_rule(end: Option<StoreEnd>, stays: bool) -> bool {
        stays <==> end == Some(StoreEnd::Created)
    }

    pub open spec fn final_fence_rule(needs_money: bool, end: Option<StoreEnd>, sealed: bool, personal: bool, again: bool) -> bool {
        !again <==> end == Some(StoreEnd::Created) && sealed && personal && !needs_money
    }

    pub open spec fn personal_command_rule(bound: bool, permission_ends: bool, permitted: bool, owner: Option<Owner<'_>>, caller: &str, personal: bool) -> bool {
        personal <==> {
            &&& (owner matches Some(owner) && owner.person && owner.subject@ == caller@)
            &&& permitted
            &&& !bound
            &&& !permission_ends
        }
    }
}
