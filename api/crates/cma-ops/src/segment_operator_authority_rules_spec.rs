verus! {
pub open spec fn segment_operator_inventory_rule(access: SegmentAccess, inventory: Seq<&str>, gate: &str, admission: &str, result: Result<(), &str>) -> bool {
    let gate_access = access is GateRead || access is GateWrite;
    let has_gate = exists |i:int| 0 <= i < inventory.len() && (#[trigger] inventory[i])@ == gate@;
    let has_admission = exists |i:int| 0 <= i < inventory.len() && (#[trigger] inventory[i])@ == admission@;
    match result {
        Ok(_) => !gate_access || (has_gate && has_admission),
        Err(error) => gate_access && !(has_gate && has_admission)
            && error@ == "gate schema is not registered in the verified migration inventory"@,
    }
}

pub open spec fn segment_operator_collection_actions_rule(
    access: SegmentAccess,
    name: &str,
    collections: SegmentCollectionNames<'_>,
    result: &[&str],
) -> bool {
    let audit = access is Audit;
    let head = name@ == collections.heads@;
    let proof = access is ActiveProof && (head || name@ == collections.segments@
        || name@ == collections.audits@ || name@ == collections.projections@);
    let writes = audit && (name@ == collections.projections@ || name@ == collections.evidence@
        || name@ == collections.audits@);
    let keys = result@.map_values(|action: &str| action@);
    if !(audit || proof) {
        keys =~= seq!["listIndexes"@]
    } else if head {
        keys =~= seq!["listIndexes"@, "find"@, "update"@]
    } else if writes {
        keys =~= seq!["listIndexes"@, "find"@, "insert"@, "update"@]
    } else {
        keys =~= seq!["listIndexes"@, "find"@]
    }
}

pub open spec fn segment_grant_view(grant: SegmentGrant<'_>) -> (Seq<char>, Seq<Seq<char>>) {
    (grant.collection@, grant.actions@.map_values(|action: &str| action@))
}

pub open spec fn segment_operator_role_plan_rule(
    access: SegmentAccess,
    deletion_records: &str,
    legacy_answers: &str,
    active_proofs: &str,
    writer_gate: &str,
    result: SegmentRolePlan<'_>,
) -> bool {
    result.include_inventory == !(access is LegacyAnswer)
        && result.trailing@.map_values(|grant: SegmentGrant<'_>| segment_grant_view(grant))
            =~= segment_operator_trailing(access, deletion_records, legacy_answers, active_proofs, writer_gate)
}

pub open spec fn segment_operator_trailing(
    access: SegmentAccess,
    deletion_records: &str,
    legacy_answers: &str,
    active_proofs: &str,
    writer_gate: &str,
) -> Seq<(Seq<char>, Seq<Seq<char>>)> {
    let find = seq!["find"@];
    let find_update = seq!["find"@, "update"@];
    let write = seq!["find"@, "insert"@, "update"@];
    let write_indexes = write.push("listIndexes"@);
    let extra = match access {
        SegmentAccess::LegacyAnswer => seq![
            ("agents"@, find_update),
            ("agent_log"@, find),
            ("sandbox_admissions"@, seq!["insert"@, "update"@]),
            (deletion_records@, find),
            (legacy_answers@, write_indexes),
        ],
        SegmentAccess::Audit => seq![
            ("agents"@, find_update),
            ("agent_log"@, seq!["find"@, "listIndexes"@]),
        ],
        SegmentAccess::ActiveProof => seq![
            ("agents"@, find_update),
            ("agent_log"@, seq!["find"@, "listIndexes"@]),
            (active_proofs@, write_indexes),
        ],
        SegmentAccess::GateRead => seq![(writer_gate@, find)],
        SegmentAccess::GateWrite => seq![(writer_gate@, write)],
    };
    extra.push((""@, seq!["listCollections"@]))
}

pub open spec fn segment_operator_exact_scope_rule(shared: bool, result: bool) -> bool {
    result != shared
}

pub open spec fn segment_operator_inventory_grant(
    access: SegmentAccess, collections: &SegmentRoleCollections<'_>, i: int, grant: SegmentGrant<'_>,
) -> bool {
    grant.collection@ == collections.inventory@[i]@
        && segment_operator_collection_actions_rule(access, collections.inventory@[i], SegmentCollectionNames {
            heads: collections.heads,
            segments: collections.segments,
            audits: collections.audits,
            projections: collections.projections,
            evidence: collections.evidence,
        }, grant.actions)
}

pub open spec fn segment_operator_role_grants_rule(
    access: SegmentAccess, collections: &SegmentRoleCollections<'_>, result: SegmentOperatorGrants<'_>,
) -> bool {
    let inventory_len = if access is LegacyAnswer { 0 } else { collections.inventory@.len() };
    let trailing = segment_operator_trailing(
        access, collections.deletion_records, collections.legacy_answers, collections.active_proofs, collections.writer_gate,
    );
    result.include_inventory == !(access is LegacyAnswer)
        && result.grants@.len() == inventory_len + trailing.len()
        && (forall |i:int| 0 <= i < inventory_len
            ==> segment_operator_inventory_grant(access, collections, i, #[trigger] result.grants@[i]))
        && (forall |i:int| inventory_len <= i < result.grants@.len()
            ==> segment_grant_view(#[trigger] result.grants@[i]) == trailing[i - inventory_len])
}

pub open spec fn segment_operator_grant_matches(
    grant: SegmentGrant<'_>,
    collection: &str,
    action: &str,
) -> bool {
    grant.collection@ == collection@ && (exists |i:int| 0 <= i < grant.actions@.len()
        && (#[trigger] grant.actions@[i])@ == action@)
}

pub open spec fn segment_operator_exact_grant_rule(
    fields: usize,
    observed_database: Option<&str>,
    observed_collection: Option<&str>,
    database: &str,
    action: Option<&str>,
    grants: Seq<SegmentGrant<'_>>,
    result: bool,
) -> bool {
    let allowed = match (observed_database, observed_collection, action) {
        (Some(db), Some(collection), Some(offered_action)) => fields == 2 && db@ == database@
            && (exists |i:int| 0 <= i < grants.len()
                && segment_operator_grant_matches(#[trigger] grants[i], collection, offered_action)),
        _ => false,
    };
    result == allowed
}
}
