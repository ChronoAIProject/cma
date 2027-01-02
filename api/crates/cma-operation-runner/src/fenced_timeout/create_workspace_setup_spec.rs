use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn workspace_valid_commit(commit: &str) -> bool {
    let bytes = commit.spec_bytes();
    (bytes.len() == 40 || bytes.len() == 64) && crate::workspace::hex_prefix(bytes, bytes.len() as int)
}

pub open spec fn initialize_source_invalid(source: InitializeSource<'_>) -> bool {
    source matches InitializeSource::Snapshot { recorded_commit: Some(commit), .. } && !workspace_valid_commit(commit)
}

pub open spec fn initialize_source_plan_rule(source: InitializeSource<'_>, plan: InitializeSourcePlan<'_>) -> bool {
    match (source, plan) {
        (InitializeSource::Snapshot { url, reference, recorded_commit }, InitializeSourcePlan::Snapshot { url: selected_url, reference: selected }) => {
            url@ == selected_url@ && match recorded_commit { Some(commit) => selected == Some(commit), None => selected == reference }
        },
        (InitializeSource::PublicSnapshot { url, commit }, InitializeSourcePlan::PublicSnapshot { url: selected_url, commit: selected_commit }) => (url@, commit@) == (selected_url@, selected_commit@),
        (InitializeSource::Git { url, reference }, InitializeSourcePlan::Clone { url: selected_url, reference: selected_reference }) => url@ == selected_url@ && reference == selected_reference,
        _ => source is Empty && plan is Init,
    }
}

pub open spec fn initialize_request_plan_result<P,E>(
    status: WorkspaceStatus, lease: &ActiveOpLease, workspace: &str, name: &str, source: InitializeSource<'_>, location: InitializeProfileLocation<'_>,
    execution: Option<InitializeExecution>, provenance: InitializeProvenance<P,E>, action: InitializeRequestAction<'_,P,E>,
) -> bool {
    let facts = cma_sandbox_domain::lease::lease_facts(lease);
    let admitted = status is Preparing && facts.1 is CreateWorkspace;
    let observed = provenance matches InitializeProvenance::Read(Ok(_));
    let provenance_failed = provenance matches InitializeProvenance::Read(Err(_));
    let invalid = initialize_source_invalid(source);
    &&& (action is Conflict <==> !admitted)
    &&& (action is ResolveProvenance <==> admitted && provenance is Unread)
    &&& (action is ProvenanceRefused <==> admitted && provenance_failed)
    &&& (action is InvalidSourceCommit <==> admitted && observed && invalid)
    &&& (action is MissingExecution <==> admitted && observed && !invalid && execution is None)
    &&& (action is Build <==> admitted && observed && !invalid && execution is Some)
    &&& (action matches InitializeRequestAction::ProvenanceRefused(error) ==> provenance == InitializeProvenance::Read(Err(error)))
    &&& (action matches InitializeRequestAction::Build(plan) ==> {
        &&& provenance == InitializeProvenance::Read(Ok(plan.provenance))
        &&& (plan.workspace@,plan.name@) == (workspace@,name@)
        &&& initialize_source_plan_rule(source,plan.source)
        &&& plan.connection == match location { InitializeProfileLocation::Snapshot { connection } => connection, _ => None }
        &&& execution matches Some(execution) && plan.clone_depth == execution.clone_depth
            && plan.command_seconds <= execution.command_seconds && plan.command_seconds <= 180
            && (plan.command_seconds == execution.command_seconds || plan.command_seconds == 180)
            && plan.total_seconds <= execution.total_seconds && plan.total_seconds <= 180
            && (plan.total_seconds == execution.total_seconds || plan.total_seconds == 180)
        &&& plan.operation@ == facts.0 && plan.write_fence == facts.2
        &&& cma_sandbox_domain::lease::lease_origin_rule(lease,plan.origin_fence)
        &&& plan.action@ == "initialize-workspace"@
    })
}

pub open spec fn initialize_commands_result(preparation: Seq<String>, credentials: Seq<String>, commands: Seq<String>) -> bool {
    commands == preparation + credentials
}

pub open spec fn workspace_resolved_commit_bytes(commit: &str, bytes: Seq<u8>) -> bool {
    let input = commit.spec_bytes();
    bytes.len() == input.len() && forall|i: int| 0 <= i < input.len() ==> #[trigger] bytes[i] == crate::workspace::folded_ascii(input[i])
}

pub open spec fn workspace_resolved_commit_result(commit: &str, result: Option<Vec<u8>>) -> bool {
    (result is Some <==> workspace_valid_commit(commit))
        && (result matches Some(bytes) ==> workspace_resolved_commit_bytes(commit, bytes@))
}

pub open spec fn initialized_commit_plan_result<T>(source: InitializeStoredSource, resolved: &str, source_commit: Option<T>, plan: Option<InitializedCommitPlan<T>>) -> bool {
    (plan is Some <==> workspace_valid_commit(resolved))
        && (plan matches Some(p) ==> {
            &&& workspace_resolved_commit_bytes(resolved, p.resolved@)
            &&& (p.source is Keep <==> source is Other)
            &&& (p.source is Replace <==> source is Snapshot || source is PublicSnapshot)
            &&& (p.source matches InitializeSourceWrite::Replace(received) ==> received == source_commit)
        })
}

pub open spec fn initialization_owner_reply_result<T,E>(observed: Option<Result<T,E>>, expired: E, reply: Result<T,E>) -> bool {
    reply == match observed { Some(reply) => reply, None => Err(expired) }
}

pub open spec fn initialization_timed_reply_result<T,E>(observed: Result<T,E>, reply: Result<Option<T>,E>) -> bool {
    match observed {
        Ok(reply_value) => reply == Ok(Some(reply_value)),
        Err(error) => reply == Err(error),
    }
}

pub open spec fn retained_workspace_pod_read_result<T,E>(observed: Result<Result<Option<T>,E>,E>, result: Result<Option<T>,E>) -> bool {
    match observed {
        Ok(reply) => result == reply,
        Err(error) => result == Err(error),
    }
}

}
