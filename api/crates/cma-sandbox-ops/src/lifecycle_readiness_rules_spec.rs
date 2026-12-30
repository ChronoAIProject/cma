verus! {
pub open spec fn lifecycle_takeover_retry_rule(attempt: u8, temporary: bool, result: Option<u64>) -> bool {
    match result {
        Some(delay) => temporary && ((attempt == 0 && delay == 100) || (attempt == 1 && delay == 250)),
        None => !temporary || attempt >= 2,
    }
}
pub open spec fn lifecycle_readiness_delay_rule(seconds: u64, result: u64) -> bool {
    (seconds < 3 ==> result == 25) && (3 <= seconds < 10 ==> result == 100) && (seconds >= 10 ==> result == 500)
}
pub open spec fn lifecycle_public_allocation_rule(writer: bool, managed: bool, image: bool, result: bool) -> bool {
    result <==> (writer && managed && image)
}
pub open spec fn lifecycle_public_initial_rule(message: bool, allocated: bool, enabled: bool, result: bool) -> bool {
    result <==> (message && enabled && !allocated)
}
pub open spec fn lifecycle_parent_readiness_rule(active: bool, workspace: Option<bool>, result: ParentReadiness) -> bool {
    match result {
        ParentReadiness::Pending => !active || workspace == Some(false),
        ParentReadiness::Ready => active && workspace == Some(true),
        ParentReadiness::List => active && workspace.is_none(),
    }
}
pub open spec fn commit_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}
pub open spec fn lifecycle_commit_rule(commit: &[u8], result: bool) -> bool {
    result <==> ((commit@.len() == 40 || commit@.len() == 64) && (forall|j: int| 0 <= j < commit@.len() ==> commit_hex(commit@[j])))
}

pub open spec fn cold_sandbox_timeout(class: Seq<u8>) -> bool {
    class.len() == b"sandbox_create_timeout"@.len()
        && crate::rules::prefix_matches(class, b"sandbox_create_timeout"@)
}

pub open spec fn repository_failure(class: Seq<u8>) -> bool {
    crate::rules::prefix_matches(class, b"repository_"@)
}

pub open spec fn workspace_observation_rule(failed: bool, class: Option<&[u8]>, result: WorkspaceObservation) -> bool {
    let timeout = class.is_some() && cold_sandbox_timeout(class.unwrap()@);
    let repository = class.is_some() && repository_failure(class.unwrap()@);
    match result {
        WorkspaceObservation::ObserveParent => !failed,
        WorkspaceObservation::ColdSandboxTimeout => failed && timeout,
        WorkspaceObservation::RepositoryFailure => failed && !timeout && repository,
        WorkspaceObservation::WorkspaceFailure => failed && !timeout && !repository,
    }
}

pub open spec fn sandbox_observation_rule(
    workspace_parent: Option<&str>, requested: &str, terminal: bool, result: SandboxObservation
) -> bool {
    let other_parent = workspace_parent.is_some() && workspace_parent.unwrap()@ != requested@;
    match result {
        SandboxObservation::Accepted => !terminal && !other_parent,
        SandboxObservation::WorkspaceBelongsToAnotherSandbox => other_parent,
        SandboxObservation::SandboxFailed => terminal && !other_parent,
    }
}

pub open spec fn first_ready_workspace_rule(ready: &[bool], result: Option<usize>) -> bool {
    match result {
        None => forall|i: int| 0 <= i < ready@.len() ==> !ready@[i],
        Some(index) => 0 <= index < ready@.len() && ready@[index as int]
            && (forall|i: int| 0 <= i < index ==> !ready@[i]),
    }
}
}
