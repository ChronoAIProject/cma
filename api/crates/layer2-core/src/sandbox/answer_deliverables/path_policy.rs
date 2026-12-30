//! Candidate selection for runtime answer-deliverable file reads.

pub(super) enum DeliverablePathRoute {
    RefuseRoot,
    HomeRelative(usize),
    Relative(usize),
}

pub(super) fn deliverable_home_offset(path: &str, sandbox_home: &str) -> Option<usize> {
    path.strip_prefix(sandbox_home)?;
    // The file API reads from /home, including the Agent's cma directory.
    path.strip_prefix("/home/")?;
    Some("/home/".len())
}

pub(super) fn deliverable_path_route(
    path: &str,
    sandbox_home: &str,
    sandbox_root: &str,
) -> DeliverablePathRoute {
    if matches!(path, "" | "." | "./") || path == sandbox_home || path == sandbox_root {
        return DeliverablePathRoute::RefuseRoot;
    }
    if let Some(offset) = deliverable_home_offset(path, sandbox_home) {
        DeliverablePathRoute::HomeRelative(offset)
    } else {
        DeliverablePathRoute::Relative(if path.starts_with("./") { 2 } else { 0 })
    }
}

pub(super) fn deliverable_fallback(
    relative: &str,
    prefix: Option<&str>,
    first_not_found: bool,
) -> bool {
    prefix.is_some_and(|prefix| {
        first_not_found && !relative.is_empty() && !relative.starts_with(&format!("{prefix}/"))
    })
}
