verus! {

pub open spec fn text(kept: Option<&str>) -> Option<Seq<char>> {
    match kept { Some(kept) => Some(kept@), None => None }
}

pub open spec fn stored_text(kept: Option<String>) -> Option<Seq<char>> {
    match kept { Some(kept) => Some(kept@), None => None }
}

pub open spec fn runtime_source_rule(view: SourceView<'_>, source: RuntimeSource) -> bool {
    match (view, source) {
        (SourceView::Snapshot { url, reference, .. }, RuntimeSource::RepositorySnapshot { url: sent, reference: named })
        | (SourceView::Repository { url, reference }, RuntimeSource::Clone { url: sent, reference: named }) =>
            sent@ == url@ && stored_text(named) == text(reference),
        (SourceView::PublicSnapshot { url, commit, .. }, RuntimeSource::PublicRepositorySnapshot { url: sent, commit: named }) =>
            sent@ == url@ && named@ == commit@,
        (SourceView::Empty, RuntimeSource::Init) => true,
        _ => false,
    }
}

pub open spec fn asked_source_rule(view: SourceView<'_>, asked: SourceView<'_>) -> bool {
    match (view, asked) {
        (SourceView::Snapshot { url, reference, .. }, SourceView::Snapshot { url: kept, reference: named, found }) =>
            kept@ == url@ && text(named) == text(reference) && found is None,
        (SourceView::PublicSnapshot { url, commit, .. }, SourceView::PublicSnapshot { url: kept, commit: named, found }) =>
            kept@ == url@ && named@ == commit@ && found is None,
        (SourceView::Repository { url, reference }, SourceView::Repository { url: kept, reference: named }) =>
            kept@ == url@ && text(named) == text(reference),
        (SourceView::Empty, SourceView::Empty) => true,
        _ => false,
    }
}

pub open spec fn location_connection(location: WorkspaceLocation) -> Option<Seq<char>> {
    match location {
        WorkspaceLocation::RepositorySnapshot { connection_id, .. } => stored_text(connection_id),
        _ => None,
    }
}

pub open spec fn request_parts_rule(
    execution: Option<ProvisioningExecution>, view: SourceView<'_>, location: &WorkspaceLocation, parts: Option<RequestParts>,
) -> bool {
    match (execution, parts) {
        (None, None) => true,
        (Some(execution), Some(parts)) => {
            &&& runtime_source_rule(view, parts.source)
            &&& parts.clone_depth == execution.clone_depth
            &&& stored_text(parts.connection) == location_connection(*location)
        },
        _ => false,
    }
}

pub open spec fn observed_parts_rule<Recovery>(
    status: WorkspaceStatus, commit: Option<&str>, recovery: Option<&Recovery>, execution: Option<ProvisioningExecution>,
    view: SourceView<'_>, location: &WorkspaceLocation, parts: Option<RequestParts>,
) -> bool {
    if status is Preparing && commit is None && recovery is None {
        request_parts_rule(execution, view, location, parts)
    } else {
        parts is None
    }
}

/// The commit slot of a snapshot. Other sources have none.
pub open spec fn found_commit(view: SourceView<'_>) -> Option<Option<Seq<char>>> {
    match view {
        SourceView::Snapshot { found, .. } => Some(text(found)),
        SourceView::PublicSnapshot { found, .. } => Some(text(found)),
        _ => None,
    }
}

pub open spec fn found_commit_rule(view: SourceView<'_>, recovery: Option<Option<AttemptEvidence<'_>>>, proved: bool) -> bool {
    proved == match (recovery, found_commit(view)) {
        (None, _) | (_, None) => true,
        (Some(newest), Some(found)) => match newest {
            None => found is None,
            Some(newest) => match newest.completed {
                Some(completed) => found is Some && found == text(completed),
                None => found == text(newest.initialized),
            },
        },
    }
}

pub open spec fn same_source_fields(left: RuntimeSource, right: RuntimeSource) -> bool {
    match (left, right) {
        (RuntimeSource::RepositorySnapshot { url: a, reference: x }, RuntimeSource::RepositorySnapshot { url: b, reference: y }) =>
            a@ == b@ && stored_text(x) == stored_text(y),
        (RuntimeSource::Clone { url: a, reference: x }, RuntimeSource::Clone { url: b, reference: y }) =>
            a@ == b@ && stored_text(x) == stored_text(y),
        (RuntimeSource::PublicRepositorySnapshot { url: a, commit: x }, RuntimeSource::PublicRepositorySnapshot { url: b, commit: y }) =>
            a@ == b@ && x@ == y@,
        (RuntimeSource::Init, RuntimeSource::Init) => true,
        _ => false,
    }
}

pub open spec fn same_request_fields(left: WorkspaceRequest, right: WorkspaceRequest) -> bool {
    &&& left.operation_id@ == right.operation_id@
    &&& left.request_sha256@ == right.request_sha256@
    &&& left.workspace_id@ == right.workspace_id@
    &&& left.name@ == right.name@
    &&& same_source_fields(left.source, right.source)
    &&& left.clone_depth == right.clone_depth
    &&& stored_text(left.repository_connection_id) == stored_text(right.repository_connection_id)
}

pub open spec fn prepare_recovery_kept_rule(recovery: Option<KeptRecovery<'_>>, kept: bool) -> bool {
    kept == match recovery {
        None => true,
        Some(stored) => {
            &&& stored.kept_binding@ == stored.binding@
            &&& same_request_fields(*stored.kept_request, *stored.request)
            &&& 1 <= stored.attempts <= 64
        },
    }
}

pub open spec fn attempt_settlement_rule(
    newest: Option<&str>, operation: &str, failed: bool, view: SourceView<'_>, settlement: AttemptSettlement<'_>,
) -> bool {
    if text(newest) != Some(operation@) {
        settlement is Other
    } else if failed || found_commit(view) is None {
        settlement is Outcome
    } else {
        match settlement {
            AttemptSettlement::Initialized(found) => Some(text(found)) == found_commit(view),
            _ => false,
        }
    }
}

} // verus!
