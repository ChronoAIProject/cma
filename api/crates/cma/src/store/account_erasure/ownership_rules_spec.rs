verus! {

pub open spec fn erasure_live_owner_read_rule(
    set: InventorySet, read: Option<LiveOwnerRead>,
) -> bool {
    let expected = match set {
        InventorySet::Sandboxes => Some(("sandboxes", "owner", None, false)),
        InventorySet::Workspaces => Some(("workspaces", "owner", None, false)),
        InventorySet::Worktrees => Some(("worktrees", "owner", None, false)),
        InventorySet::Agents => Some(("agents", "owner", None, false)),
        InventorySet::Launches => Some(("trigger_launches", "owner", None, true)),
        InventorySet::Bindings => Some(("provider_bindings", "record.owner", None, true)),
        InventorySet::Triggers => Some(("trigger_definitions", "owner", None, false)),
        InventorySet::Documents => Some(("cma_document_artifacts", "owner_subject", Some("audit_owner_subject"), false)),
        _ => None,
    };
    match (expected, read) {
        (None, None) => true,
        (Some((collection, owner, audit, required)), Some(actual)) => {
            &&& actual.collection == collection
            &&& actual.owner_path == owner
            &&& actual.audit_owner_path == audit
            &&& actual.require_owner == required
        }
        _ => false,
    }
}

pub open spec fn protected_lineage(observations: Seq<bool>) -> bool {
    exists |i: int| 0 <= i < observations.len() && #[trigger] observations[i]
}

pub open spec fn missing_sidecar_id(candidate: SidecarCandidate<'_>) -> Option<&str> {
    if candidate.has_live_record { None } else { Some(candidate.id) }
}

pub open spec fn erasure_sidecar_owner_read_rule<'a>(
    set: InventorySet,
    candidates: Seq<SidecarCandidate<'a>>,
    read: Option<SidecarOwnerRead<'a>>,
) -> bool {
    match set {
        InventorySet::Agents => {
            let missing = exists |i: int| 0 <= i < candidates.len() && !(#[trigger] candidates[i]).has_live_record;
            match read {
                None => !missing,
                Some(plan) => {
                    &&& missing
                    &&& plan.collection == "agent_creation_provenance"
                    &&& plan.owner_path == "record.owner.subject"
                    &&& (plan.ids matches SidecarIds::Missing { field, ids }
                        && field == "_id" && ids@.len() == candidates.len()
                        && forall |i: int| 0 <= i < candidates.len() ==> #[trigger] ids@[i] == missing_sidecar_id(candidates[i]))
                }
            }
        }
        InventorySet::Launches => read matches Some(plan)
            && plan.collection == "trigger_launch_input_protocols" && plan.owner_path == "owner"
            && (plan.ids matches SidecarIds::Requested { field } && field == "_id"),
        InventorySet::Bindings => read matches Some(plan)
            && plan.collection == "binding_conversations" && plan.owner_path == "record.owner"
            && (plan.ids matches SidecarIds::Either { primary, secondary }
                && primary == "binding_id" && secondary == "record.binding_id"),
        _ => read is None,
    }
}

pub open spec fn erasure_row_protection_rule(
    organization_target: bool, lineage: Option<&[bool]>, plan: RowProtection,
) -> bool {
    if organization_target {
        plan is Protect
    } else {
        match lineage {
            None => plan is ReadLineage,
            Some(observations) => if protected_lineage(observations@) {
                plan is Protect
            } else {
                plan is Unprotected
            },
        }
    }
}

pub open spec fn erasure_owner_protection_rule(
    subject: &str, owners: Seq<&str>, require_owner: bool, protected: bool,
) -> bool {
    protected == ((require_owner && owners.len() == 0)
        || exists |i: int| 0 <= i < owners.len() && #[trigger] owners[i]@ != subject@)
}

pub open spec fn erasure_root_protection_rule(
    subject: &str, owner_kind: Option<&str>, owner: Option<&str>, plan: RootProtection,
) -> bool {
    let organization = owner_kind matches Some(kind) && kind@ == "organization"@;
    let foreign = owner matches Some(owner) && owner@ != subject@;
    if organization {
        plan is Organization
    } else if foreign {
        plan is Foreign
    } else {
        plan is Unprotected
    }
}

}
