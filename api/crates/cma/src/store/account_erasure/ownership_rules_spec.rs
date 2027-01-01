verus! {

pub open spec fn protected_lineage(observations: Seq<bool>) -> bool {
    exists |i: int| 0 <= i < observations.len() && #[trigger] observations[i]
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
