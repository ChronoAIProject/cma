//! Role policy for the Agent log operator command.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("segment_operator_authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SegmentAccess {
    Audit,
    ActiveProof,
    LegacyAnswer,
    GateRead,
    GateWrite,
}

/// Gate commands require both original migration registrations in the live inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_inventory_rule(access, inventory@, gate, admission, result)))]
pub fn segment_operator_inventory(
    access: SegmentAccess,
    inventory: &[&str],
    gate: &str,
    admission: &str,
) -> Result<(), &'static str> {
    if matches!(access, SegmentAccess::GateRead | SegmentAccess::GateWrite) {
        let mut has_gate = false;
        let mut has_admission = false;
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            index <= inventory.len(),
            has_gate == (exists |i:int| 0 <= i < index && (#[trigger] inventory@[i])@ == gate@),
            has_admission == (exists |i:int| 0 <= i < index && (#[trigger] inventory@[i])@ == admission@),
            decreases inventory.len() - index
        ))]
        while index < inventory.len() {
            let name = inventory[index];
            has_gate = has_gate || name == gate;
            has_admission = has_admission || name == admission;
            index += 1;
        }
        if !has_gate || !has_admission {
            return Err("gate schema is not registered in the verified migration inventory");
        }
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentCollectionNames<'a> {
    pub heads: &'a str,
    pub segments: &'a str,
    pub audits: &'a str,
    pub projections: &'a str,
    pub evidence: &'a str,
}

/// The application's current inventory is inspected in order, with exactly these privileges per record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_collection_actions_rule(access, name, collections, result)))]
pub fn segment_operator_collection_actions(
    access: SegmentAccess,
    name: &str,
    collections: SegmentCollectionNames<'_>,
) -> &'static [&'static str] {
    let accessible = match access {
        SegmentAccess::Audit => true,
        SegmentAccess::ActiveProof => {
            name == collections.heads
                || name == collections.segments
                || name == collections.audits
                || name == collections.projections
        }
        _ => false,
    };
    if !accessible {
        &["listIndexes"]
    } else if name == collections.heads {
        &["listIndexes", "find", "update"]
    } else if matches!(access, SegmentAccess::Audit)
        && (name == collections.projections
            || name == collections.evidence
            || name == collections.audits)
    {
        &["listIndexes", "find", "insert", "update"]
    } else {
        &["listIndexes", "find"]
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentGrant<'a> {
    pub collection: &'a str,
    pub actions: &'static [&'static str],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentRolePlan<'a> {
    pub include_inventory: bool,
    pub trailing: Vec<SegmentGrant<'a>>,
}

/// The role appends these grants in order after the inventory, when one is needed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_role_plan_rule(access, deletion_records, legacy_answers, active_proofs, writer_gate, result)))]
pub fn segment_operator_role_plan<'a>(
    access: SegmentAccess,
    deletion_records: &'a str,
    legacy_answers: &'a str,
    active_proofs: &'a str,
    writer_gate: &'a str,
) -> SegmentRolePlan<'a> {
    let mut trailing = Vec::new();
    let include_inventory = !matches!(access, SegmentAccess::LegacyAnswer);
    match access {
        SegmentAccess::LegacyAnswer => {
            trailing.push(SegmentGrant {
                collection: "agents",
                actions: &["find", "update"],
            });
            trailing.push(SegmentGrant {
                collection: "agent_log",
                actions: &["find"],
            });
            trailing.push(SegmentGrant {
                collection: "sandbox_admissions",
                actions: &["insert", "update"],
            });
            trailing.push(SegmentGrant {
                collection: deletion_records,
                actions: &["find"],
            });
            trailing.push(SegmentGrant {
                collection: legacy_answers,
                actions: &["find", "insert", "update", "listIndexes"],
            });
        }
        SegmentAccess::Audit | SegmentAccess::ActiveProof => {
            trailing.push(SegmentGrant {
                collection: "agents",
                actions: &["find", "update"],
            });
            trailing.push(SegmentGrant {
                collection: "agent_log",
                actions: &["find", "listIndexes"],
            });
            if matches!(access, SegmentAccess::ActiveProof) {
                trailing.push(SegmentGrant {
                    collection: active_proofs,
                    actions: &["find", "insert", "update", "listIndexes"],
                });
            }
        }
        SegmentAccess::GateRead => trailing.push(SegmentGrant {
            collection: writer_gate,
            actions: &["find"],
        }),
        SegmentAccess::GateWrite => trailing.push(SegmentGrant {
            collection: writer_gate,
            actions: &["find", "insert", "update"],
        }),
    }
    trailing.push(SegmentGrant {
        collection: "",
        actions: &["listCollections"],
    });
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let expected = segment_operator_trailing(access, deletion_records, legacy_answers, active_proofs, writer_gate);
        let observed = trailing@.map_values(|grant: SegmentGrant<'_>| segment_grant_view(grant));
        vstd::assert_seqs_equal!(observed == expected, i => {
            vstd::assert_seqs_equal!(observed[i].1 == expected[i].1);
        });
    }
    SegmentRolePlan {
        include_inventory,
        trailing,
    }
}

/// The shared role is the minimum check. Isolated mode also reads the exact grants.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_exact_scope_rule(shared, result)))]
pub fn segment_operator_exact_scope(shared: bool) -> bool {
    !shared
}

/// The application supplies the existing migration-owned names and inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentRoleCollections<'a> {
    pub inventory: &'a [&'a str],
    pub heads: &'a str,
    pub segments: &'a str,
    pub audits: &'a str,
    pub projections: &'a str,
    pub evidence: &'a str,
    pub deletion_records: &'a str,
    pub legacy_answers: &'a str,
    pub active_proofs: &'a str,
    pub writer_gate: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentOperatorGrants<'a> {
    pub include_inventory: bool,
    pub grants: Vec<SegmentGrant<'a>>,
}

/// Produce the complete ordered scope for the requested role.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_role_grants_rule(access, collections, result)))]
pub fn segment_operator_role_grants<'a>(
    access: SegmentAccess,
    collections: &SegmentRoleCollections<'a>,
) -> SegmentOperatorGrants<'a> {
    let tail = segment_operator_role_plan(
        access,
        collections.deletion_records,
        collections.legacy_answers,
        collections.active_proofs,
        collections.writer_gate,
    );
    let mut grants = Vec::new();
    let mut index = 0;
    if tail.include_inventory {
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            index <= collections.inventory.len(),
            index == grants.len(),
            forall |i:int| 0 <= i < index ==> segment_operator_inventory_grant(access, collections, i, #[trigger] grants@[i]),
            decreases collections.inventory.len() - index
        ))]
        while index < collections.inventory.len() {
            let collection = collections.inventory[index];
            let actions = segment_operator_collection_actions(
                access,
                collection,
                SegmentCollectionNames {
                    heads: collections.heads,
                    segments: collections.segments,
                    audits: collections.audits,
                    projections: collections.projections,
                    evidence: collections.evidence,
                },
            );
            grants.push(SegmentGrant {
                collection,
                actions,
            });
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(segment_operator_inventory_grant(access, collections, index as int, grants@[index as int]));
            }
            index += 1;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost prefix = grants@; }
    let mut extra = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        extra <= tail.trailing.len(),
        grants@.len() == prefix.len() + extra,
        forall |i:int| 0 <= i < prefix.len() ==> (#[trigger] grants@[i]) == prefix[i],
        forall |i:int| prefix.len() <= i < grants@.len() ==> (#[trigger] grants@[i]) == tail.trailing@[i - prefix.len()],
        decreases tail.trailing.len() - extra
    ))]
    while extra < tail.trailing.len() {
        let grant = &tail.trailing[extra];
        grants.push(SegmentGrant {
            collection: grant.collection,
            actions: grant.actions,
        });
        extra += 1;
    }
    SegmentOperatorGrants {
        include_inventory: tail.include_inventory,
        grants,
    }
}

/// An isolated credential admits only a literal action on one exact planned resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_exact_grant_rule(fields, observed_database, observed_collection, database, action, grants@, result)))]
pub fn segment_operator_exact_grant(
    fields: usize,
    observed_database: Option<&str>,
    observed_collection: Option<&str>,
    database: &str,
    action: Option<&str>,
    grants: &[SegmentGrant<'_>],
) -> bool {
    let (Some(observed_db), Some(collection), Some(offered_action)) =
        (observed_database, observed_collection, action)
    else {
        return false;
    };
    if fields != 2 || observed_db != database {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= grants.len(),
        fields == 2 && observed_db@ == database@,
        observed_database == Some(observed_db),
        observed_collection == Some(collection),
        action == Some(offered_action),
        forall |i:int| 0 <= i < index ==> !segment_operator_grant_matches(#[trigger] grants@[i], collection, offered_action),
        decreases grants.len() - index
    ))]
    while index < grants.len() {
        let grant = &grants[index];
        if grant.collection == collection {
            let mut offset = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(invariant
                index < grants.len(),
                fields == 2 && observed_db@ == database@,
                observed_database == Some(observed_db),
                observed_collection == Some(collection),
                action == Some(offered_action),
                *grant == grants@[index as int],
                grant.collection@ == collection@,
                offset <= grant.actions.len(),
                forall |i:int| 0 <= i < offset ==> (#[trigger] grant.actions@[i])@ != offered_action@,
                decreases grant.actions.len() - offset
            ))]
            while offset < grant.actions.len() {
                if grant.actions[offset] == offered_action {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(grant.actions@[offset as int]@ == offered_action@);
                        assert(segment_operator_grant_matches(grants@[index as int], collection, offered_action));
                        assert(exists |i:int| 0 <= i < grants@.len()
                            && segment_operator_grant_matches(#[trigger] grants@[i], collection, offered_action)) by {
                            assert(0 <= index < grants@.len());
                            assert(segment_operator_grant_matches(grants@[index as int], collection, offered_action));
                        }
                    }
                    return true;
                }
                offset += 1;
            }
        }
        index += 1;
    }
    false
}
