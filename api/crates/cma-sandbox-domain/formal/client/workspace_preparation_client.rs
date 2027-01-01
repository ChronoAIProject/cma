use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource as RuntimeSource};
use cma_sandbox_domain::execution::ProvisioningExecution;
use cma_sandbox_domain::profiles::WorkspaceLocation;
use cma_sandbox_domain::status::WorkspaceStatus;
use cma_sandbox_domain::workspace::preparation::*;
use vstd::prelude::*;

verus! {

spec fn sent_snapshot(source: RuntimeSource, address: Seq<char>, name: Option<Seq<char>>) -> bool {
    match source {
        RuntimeSource::RepositorySnapshot { url, reference } => url@ == address && stored_text(reference) == name,
        _ => false,
    }
}

spec fn sent_public(source: RuntimeSource, address: Seq<char>, asked: Seq<char>) -> bool {
    match source {
        RuntimeSource::PublicRepositorySnapshot { url, commit } => url@ == address && commit@ == asked,
        _ => false,
    }
}

spec fn sent_clone(source: RuntimeSource, address: Seq<char>, name: Option<Seq<char>>) -> bool {
    match source {
        RuntimeSource::Clone { url, reference } => url@ == address && stored_text(reference) == name,
        _ => false,
    }
}

spec fn asks_snapshot(source: SourceView<'_>, address: Seq<char>, name: Option<Seq<char>>) -> bool {
    match source {
        SourceView::Snapshot { url, reference, found } => url@ == address && text(reference) == name && found is None,
        _ => false,
    }
}

spec fn asks_public(source: SourceView<'_>, address: Seq<char>, asked: Seq<char>) -> bool {
    match source {
        SourceView::PublicSnapshot { url, commit, found } => url@ == address && commit@ == asked && found is None,
        _ => false,
    }
}

spec fn asks_clone(source: SourceView<'_>, address: Seq<char>, name: Option<Seq<char>>) -> bool {
    match source {
        SourceView::Repository { url, reference } => url@ == address && text(reference) == name,
        _ => false,
    }
}

spec fn keeps(settlement: AttemptSettlement<'_>, commit: Seq<char>) -> bool {
    match settlement {
        AttemptSettlement::Initialized(found) => text(found) == Some(commit),
        _ => false,
    }
}

pub fn check_runtime_source(url: &str, name: &str, found: &str) {
    let snapshot = runtime_source(SourceView::Snapshot { url, reference: Some(name), found: Some(found) });
    let public = runtime_source(SourceView::PublicSnapshot { url, commit: name, found: Some(found) });
    let clone = runtime_source(SourceView::Repository { url, reference: None });
    let empty = runtime_source(SourceView::Empty);
    let ghost exact = sent_snapshot(snapshot, url@, Some(name@)) && sent_public(public, url@, name@)
        && sent_clone(clone, url@, None) && empty is Init;
    assert(exact); // checks runtime_source_rule with workspace_preparation_client::check_runtime_source in workspace_preparation::the_runtime_gets_the_stored_source
}

pub fn check_asked_source(url: &str, name: &str, commit: &str) {
    let snapshot = asked_source(SourceView::Snapshot { url, reference: Some(name), found: Some(commit) });
    let public = asked_source(SourceView::PublicSnapshot { url, commit: name, found: Some(commit) });
    let clone = asked_source(SourceView::Repository { url, reference: Some(name) });
    let empty = asked_source(SourceView::Empty);
    let ghost exact = asks_snapshot(snapshot, url@, Some(name@)) && asks_public(public, url@, name@)
        && asks_clone(clone, url@, Some(name@)) && empty is Empty;
    assert(exact); // checks asked_source_rule with workspace_preparation_client::check_asked_source in workspace_preparation::the_digest_binds_every_field_but_the_found_commit
}

pub fn check_request_parts(limits: ProvisioningExecution, private: &WorkspaceLocation, url: &str)
    requires location_connection(*private) == Some(url@),
{
    let view = SourceView::Snapshot { url, reference: None, found: None };
    let whole = request_parts(Some(limits), view, private);
    let unlimited = request_parts(None, view, private);
    let ghost exact = whole is Some && whole->0.clone_depth == limits.clone_depth
        && stored_text(whole->0.connection) == Some(url@) && whole->0.source is RepositorySnapshot && unlimited is None;
    assert(exact); // checks request_parts_rule with workspace_preparation_client::check_request_parts in workspace_preparation::a_request_needs_the_execution_limits
}

pub fn check_observed_parts(limits: ProvisioningExecution, location: &WorkspaceLocation, commit: &str, recovery: &u8) {
    let first = observed_parts::<u8>(WorkspaceStatus::Preparing, None, None, Some(limits), SourceView::Empty, location);
    let ready = observed_parts::<u8>(WorkspaceStatus::Ready, None, None, Some(limits), SourceView::Empty, location);
    let done = observed_parts::<u8>(WorkspaceStatus::Preparing, Some(commit), None, Some(limits), SourceView::Empty, location);
    let again = observed_parts(WorkspaceStatus::Preparing, None, Some(recovery), Some(limits), SourceView::Empty, location);
    let ghost exact = first is Some && first->0.source is Init && ready is None && done is None && again is None;
    assert(exact); // checks observed_parts_rule with workspace_preparation_client::check_observed_parts in workspace_preparation::only_a_first_preparation_keeps_a_sample
}

pub fn check_found_commit(url: &str, commit: &str, other: &str)
    requires commit@ != other@,
{
    let view = SourceView::Snapshot { url, reference: None, found: Some(commit) };
    let bare = SourceView::PublicSnapshot { url, commit, found: None };
    let finished = found_commit_is_proved(view, Some(Some(AttemptEvidence { completed: Some(Some(commit)), initialized: None })));
    let changed = found_commit_is_proved(view, Some(Some(AttemptEvidence { completed: Some(Some(other)), initialized: Some(commit) })));
    let unproved = found_commit_is_proved(bare, Some(Some(AttemptEvidence { completed: Some(None), initialized: None })));
    let started = found_commit_is_proved(view, Some(Some(AttemptEvidence { completed: None, initialized: Some(commit) })));
    let unstarted = found_commit_is_proved(view, Some(None));
    let first = found_commit_is_proved(view, None);
    let empty = found_commit_is_proved(SourceView::Empty, Some(None));
    let ghost exact = finished && !changed && !unproved && started && !unstarted && first && empty;
    assert(exact); // checks found_commit_rule with workspace_preparation_client::check_found_commit in workspace_preparation::the_newest_attempt_proves_the_found_commit
}

pub fn check_kept_recovery(binding: &str, other: &str, request: &WorkspaceRequest, changed: &WorkspaceRequest)
    requires binding@ != other@, request.name@ != changed.name@,
{
    let kept = KeptRecovery { kept_binding: binding, binding, kept_request: request, request, attempts: 64 };
    let whole = recovery_is_kept(Some(kept));
    let foreign = recovery_is_kept(Some(KeptRecovery { binding: other, ..kept }));
    let renamed = recovery_is_kept(Some(KeptRecovery { request: changed, ..kept }));
    let unstarted = recovery_is_kept(Some(KeptRecovery { attempts: 0, ..kept }));
    let long = recovery_is_kept(Some(KeptRecovery { attempts: 65, ..kept }));
    let none = recovery_is_kept(None);
    proof { assert(same_source_fields(request.source, request.source)); }
    let ghost exact = whole && !foreign && !renamed && !unstarted && !long && none;
    assert(exact); // checks prepare_recovery_kept_rule with workspace_preparation_client::check_kept_recovery in workspace_preparation::a_kept_recovery_belongs_to_its_workspace
}

pub fn check_attempt_settlement(own: &str, other: &str, url: &str, commit: &str)
    requires own@ != other@,
{
    let view = SourceView::PublicSnapshot { url, commit, found: Some(commit) };
    let kept = attempt_settlement(Some(own), own, false, view);
    let failed = attempt_settlement(Some(own), own, true, view);
    let plain = attempt_settlement(Some(own), own, false, SourceView::Empty);
    let foreign = attempt_settlement(Some(other), own, false, view);
    let none = attempt_settlement(None, own, true, view);
    let ghost exact = keeps(kept, commit@) && failed is Outcome && plain is Outcome && foreign is Other && none is Other;
    assert(exact); // checks attempt_settlement_rule with workspace_preparation_client::check_attempt_settlement in workspace_preparation::only_the_newest_attempt_is_settled
}

} // verus!
