verus! {

pub open spec fn startup_page_progress_rule<Cursor, E>(
    current: bool, first_error: Option<E>, items: usize, prefix: usize,
    deferred: usize, next: Option<Cursor>, progress: StartupPageProgress<Cursor, E>,
) -> bool {
    let active = current && first_error is None;
    let retry = deferred != 0 || (prefix == 0 && items != 0);
    match progress {
        StartupPageProgress::AuthorityLost => !current,
        StartupPageProgress::Error(error) => current && first_error == Some(error),
        StartupPageProgress::Retry => active && retry,
        StartupPageProgress::ContinueAt(index) => active && !retry && prefix < items
            && index as int + 1 == prefix as int,
        StartupPageProgress::Finished(cursor) => active && !retry && prefix >= items && cursor == next,
    }
}

pub open spec fn retain_lost_binding_rule(home: bool, runtime: Option<&[u8]>, retain: bool) -> bool {
    retain <==> (
        home && runtime is Some
            && crate::rules::prefix_matches(runtime.unwrap()@, b"agent-sandbox:"@)
    )
}

pub open spec fn registered_loss_publisher_rule<T>(
    publisher: Option<(T, bool)>,
    selected: Option<T>,
) -> bool {
    match selected {
        Some(port) => publisher == Some((port, true)),
        None => !(publisher is Some && publisher.unwrap().1),
    }
}

pub open spec fn handled_loss_rule(outcome: LossKind, handled: bool) -> bool {
    !handled <==> (outcome is Superseded || outcome is NotEligible || outcome is Error)
}

pub open spec fn startup_loss_page_rule(
    registered: bool,
    started: Option<u64>,
    placement_revision: u64,
    startup: bool,
) -> bool {
    !startup <==> (!registered || started == Some(placement_revision))
}

pub open spec fn completed_loss_revision_rule<Cursor>(
    placement_revision: u64,
    page: &StartupPage<Cursor>,
    completed: Option<u64>,
) -> bool {
    &&& (completed == Some(placement_revision)) <==>
        (match page {
            StartupPage::Settled { next } => next.is_none(),
            _ => false,
        })
    &&& completed.is_some() ==> completed.unwrap() == placement_revision
}

}
