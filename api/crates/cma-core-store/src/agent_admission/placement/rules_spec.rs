verus! {

pub open spec fn child_workspace_owner_rule(stored: Option<&str>, owner: &str, owned: bool) -> bool {
    owned <==> stored is Some && stored->Some_0@ == owner@
}

pub open spec fn child_parent_refusal_rule(
    sandbox: Option<ParentState<'_>>, owner: &str, refusal: Option<ParentRefusal>,
) -> bool {
    match sandbox {
        None => refusal == Some(ParentRefusal::Sandbox),
        Some(sandbox) => {
            let ready = sandbox.workspace is Ready;
            &&& refusal is None <==> sandbox.owner@ == owner@ && (sandbox.bootstrap || (ready && sandbox.accepts))
            &&& refusal == Some(ParentRefusal::Workspace)
                <==> sandbox.owner@ != owner@ || (!sandbox.bootstrap && !ready)
        },
    }
}

pub open spec fn child_profile_parent_rule(kind: AdmissionKind, status: SandboxStatus, ready: bool) -> bool {
    ready <==> !(kind is Profile) || status is Active
}

pub open spec fn child_cause_rule<C>(kind: AdmissionKind, by_trigger: C, by_agent: C, cause: C) -> bool {
    cause == if kind is Trigger { by_trigger } else { by_agent }
}

#[verifier::prophetic]
pub open spec fn child_initiation_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    recorded: bool, own: Option<&'a T>, given: Option<&'a T>, equal: F, result: Result<Option<&'a T>, OtherInitiation>,
) -> bool {
    match (own, given) {
        _ if !recorded => result == Ok::<Option<&'a T>, OtherInitiation>(None),
        (Some(own), Some(given)) => {
            &&& result == Ok::<Option<&'a T>, OtherInitiation>(Some(own)) || result is Err
            &&& equal.ensures((own, given), result is Ok)
        },
        _ => result is Err,
    }
}

}
