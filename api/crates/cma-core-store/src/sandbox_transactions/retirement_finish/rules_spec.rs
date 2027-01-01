verus! {

pub open spec fn sealed_events_rule<E>(
    agents: Seq<E>, workspaces: Seq<E>, status: Option<E>, events: Option<SealedEvents<E>>,
) -> bool {
    match events {
        Some(events) => {
            &&& events.children == agents.len() + workspaces.len()
            &&& events.kinds@ =~= agents + workspaces + status_events(status)
        },
        None => agents.len() + workspaces.len() > usize::MAX,
    }
}

pub open spec fn status_events<E>(status: Option<E>) -> Seq<E> {
    match status {
        Some(status) => seq![status],
        None => Seq::empty(),
    }
}

pub open spec fn seal_status_change_rule(previous: SandboxStatus, change: Option<(SandboxStatus, SandboxStatus)>) -> bool {
    change == (if previous is Retiring { None } else { Some((previous, SandboxStatus::Retiring)) })
}

pub open spec fn seal_path_rule<D>(waiting: Option<D>, path: SealPath<D>) -> bool {
    match waiting {
        Some(parent) => path == SealPath::WithParent(parent),
        None => path is AfterChildren,
    }
}

pub open spec fn merged_parent_guard_rule(
    fence: Option<u64>, status: SandboxStatus, last: i64, events: i64, guard: Option<(ParentGuard, u64)>,
) -> bool {
    let fits = last >= 0 && events >= 0 && last + events <= i64::MAX;
    match guard {
        Some((guard, first)) => {
            &&& fits
            &&& guard == ParentGuard { fence, status, last_event: LastEvent::Exactly(last) }
            &&& first == last + 1
        },
        None => !fits,
    }
}

pub open spec fn later_parent_guard_rule(fence: u64, events: i64, guard: Option<ParentGuard>) -> bool {
    match guard {
        Some(guard) => {
            &&& events >= 0
            &&& guard.fence == Some(fence) && guard.status is Retiring
            &&& guard.last_event == LastEvent::Between { least: 0, most: (i64::MAX - events) as i64 }
        },
        None => events < 0,
    }
}

pub open spec fn later_first_event_rule(last: u64, children: u64, first: Option<u64>) -> bool {
    match first {
        Some(first) => first > 0 && first + children == last,
        None => last <= children,
    }
}

}
