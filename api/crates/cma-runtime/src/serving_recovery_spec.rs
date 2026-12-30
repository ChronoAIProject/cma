verus! {

pub open spec fn observed_installation_phase_rule(
    state: ObservedInstallation, home_ready: Option<bool>, phase: Option<Phase>,
) -> bool {
    let installed = state is Completed || state is Inherited;
    let ready = match home_ready { Some(ready) => ready, None => state is Completed };
    &&& (phase == Some(Phase::Provisioned) ==> !installed)
    &&& (!installed && phase != Some(Phase::Installed) ==> phase == Some(Phase::Provisioned))
    &&& (phase == Some(Phase::Installed) ==> installed)
    &&& (phase == Some(Phase::Installed) && installed ==> ready)
    &&& (installed && ready ==> phase == Some(Phase::Installed))
    &&& ((phase is None) <==> (installed && !ready))
}

pub open spec fn shared_read_request_rule(request: FileReadRequest<'_>, read: Option<SharedFileRead<'_>>) -> bool {
    let source = match request {
        FileReadRequest::List { path, protected }
        | FileReadRequest::Read { bound: true, path, protected } => Some((path, protected)),
        _ => None,
    };
    &&& (read is Some ==> source is Some)
    &&& (source is Some ==> read is Some)
    &&& (read is Some && source is Some ==>
        read->Some_0.path@ == source->Some_0.0@ && read->Some_0.protected@ == source->Some_0.1@)
}

pub open spec fn shared_file_execution_rule(evidence: HomeReadEvidence, step: HomeReadStep) -> bool {
    let installation = evidence.installation_ready;
    let journal_clean = evidence.journal_absent == Some(true);
    let bound_clean = evidence.conflicting_bindings == Some(0usize);
    let unbound_clean = evidence.unbound_conflicts == Some(0usize);
    let refused = !installation
        || evidence.journal_absent == Some(false)
        || (journal_clean && evidence.conflicting_bindings.is_some() && !bound_clean)
        || (journal_clean && bound_clean && evidence.unbound_conflicts.is_some() && !unbound_clean);
    let fully_observed = installation && journal_clean && bound_clean && unbound_clean;
    &&& ((step is InspectJournal) <==> installation && evidence.journal_absent.is_none())
    &&& ((step is InspectBindings) <==> installation && journal_clean && evidence.conflicting_bindings.is_none())
    &&& ((step is InspectUnbound) <==> installation && journal_clean && bound_clean && evidence.unbound_conflicts.is_none())
    &&& (step is Shared ==> fully_observed)
    &&& (fully_observed ==> step is Shared)
    &&& ((step is Exclusive) <==> refused)
}

}
