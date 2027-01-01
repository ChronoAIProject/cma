use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn workspace_removal_audit_rule(
    removal: Option<(&str, &str)>,
    sandbox_id: &str,
    audit: Option<WorkspaceRemovalAudit<'_>>,
) -> bool {
    &&& (audit.is_some() <==> removal.is_some())
    &&& (audit.is_some() ==> {
        let audit = audit.unwrap();
        &&& audit.workspace_id@ == removal.unwrap().0@
        &&& audit.rt_op_id@ == removal.unwrap().1@
        &&& audit.sandbox_id@ == sandbox_id@
    })
}

}
