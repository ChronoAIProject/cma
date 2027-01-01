//! Which segment collections and indexes are complete, missing or incompatible.
use super::super::{
    writer_admission::COLLECTION as ADMISSIONS, writer_gate::COLLECTION as GATES, AUDITS, EVIDENCE,
    HEADS, PROJECTIONS, PUBLICATIONS, RECOVERY_WORK, SEGMENTS,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchemaCollection {
    Heads,
    Segments,
    Publications,
    Projections,
    Evidence,
    Audits,
    Gates,
    Admissions,
    Recovery,
    Unlisted,
}

/// Each persisted collection name selects its own fixed definition.
#[cfg_attr(verus_keep_ghost, verus_spec(collection =>
    ensures segment_schema_route_rule(name@, collection),
))]
pub fn schema_collection(name: &str) -> SchemaCollection {
    if name == HEADS {
        SchemaCollection::Heads
    } else if name == SEGMENTS {
        SchemaCollection::Segments
    } else if name == PUBLICATIONS {
        SchemaCollection::Publications
    } else if name == PROJECTIONS {
        SchemaCollection::Projections
    } else if name == EVIDENCE {
        SchemaCollection::Evidence
    } else if name == AUDITS {
        SchemaCollection::Audits
    } else if name == GATES {
        SchemaCollection::Gates
    } else if name == ADMISSIONS {
        SchemaCollection::Admissions
    } else if name == RECOVERY_WORK {
        SchemaCollection::Recovery
    } else {
        SchemaCollection::Unlisted
    }
}

/// Parts of one definition beside its strings, numbers, binary values and plain indexes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchemaExtras {
    pub previous_seal: bool,
    pub record: bool,
    pub captured_source: bool,
    pub agent_digest: bool,
    pub output_change: bool,
    pub admission_key: bool,
}

/// Each collection has exactly the special parts of its own definition.
#[cfg_attr(verus_keep_ghost, verus_spec(extras =>
    ensures segment_schema_extras_rule(collection, extras),
))]
pub fn schema_extras(collection: SchemaCollection) -> SchemaExtras {
    SchemaExtras {
        previous_seal: matches!(
            collection,
            SchemaCollection::Heads | SchemaCollection::Segments | SchemaCollection::Publications
        ),
        record: matches!(
            collection,
            SchemaCollection::Projections | SchemaCollection::Evidence
        ),
        captured_source: matches!(collection, SchemaCollection::Audits),
        agent_digest: matches!(collection, SchemaCollection::Publications),
        output_change: matches!(collection, SchemaCollection::Evidence),
        admission_key: matches!(collection, SchemaCollection::Admissions),
    }
}

/// Count the listed collections that the database has.
#[cfg_attr(verus_keep_ghost, verus_spec(present =>
    ensures segment_present_rule(names@, inventory@, present),
))]
pub fn present_collections(names: &[String], inventory: &[&str]) -> usize {
    let mut present = 0;
    let mut listed = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant listed <= inventory.len(), present <= listed,
            present == present_count(names@, inventory@.take(listed as int)),
        decreases inventory.len() - listed,
    ))]
    while listed < inventory.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(inventory@.take(listed as int + 1).drop_last() =~= inventory@.take(listed as int)); }
        if has_collection(names, inventory[listed]) {
            present += 1;
        }
        listed += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(inventory@.take(listed as int) =~= inventory@); }
    present
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures found == lists_name(names@, name@)))]
fn has_collection(names: &[String], name: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != name@,
        decreases names.len() - index,
    ))]
    while index < names.len() {
        if names[index].as_str() == name {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InventoryCheck {
    /// No collection exists. Only an Agent that already uses segments needs them.
    Agents,
    /// Every collection exists. Each one is compared with its definition.
    Steps,
    Partial,
}

/// An empty inventory asks the Agents, a complete one its definitions. Any other is partial.
#[cfg_attr(verus_keep_ghost, verus_spec(check =>
    ensures segment_inventory_check_rule(present, total, check),
))]
pub fn inventory_check(present: usize, total: usize) -> InventoryCheck {
    if present == 0 {
        InventoryCheck::Agents
    } else if present == total {
        InventoryCheck::Steps
    } else {
        InventoryCheck::Partial
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InventoryObservation {
    Agents { segmented: bool },
    Steps { pending: usize },
    Partial,
}

/// A reader starts only without segmented Agents or with a complete inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures segment_inventory_accept_rule(observed, accepted),
))]
pub fn inventory_accepted(observed: InventoryObservation) -> bool {
    match observed {
        InventoryObservation::Agents { segmented } => !segmented,
        InventoryObservation::Steps { pending } => pending == 0,
        InventoryObservation::Partial => false,
    }
}

/// How the options of an existing collection compare with its definition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstalledCollection {
    pub same_validator: bool,
    pub strict: bool,
    pub refuses_writes: bool,
    pub collated: bool,
    pub capped: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollectionPlan {
    Create,
    CompareIndexes,
    Refuse,
}

/// A missing collection is created. An existing one is never changed.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures segment_collection_plan_rule(installed, plan),
))]
pub fn collection_plan(installed: Option<InstalledCollection>) -> CollectionPlan {
    match installed {
        None => CollectionPlan::Create,
        Some(found) => {
            if found.same_validator
                && found.strict
                && found.refuses_writes
                && !found.collated
                && !matches!(found.capped, Some(true))
            {
                CollectionPlan::CompareIndexes
            } else {
                CollectionPlan::Refuse
            }
        }
    }
}

/// One primary index exists and every other installed index is part of the definition.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires forall |index: &'a I| #[trigger] primary.requires((index,)),
        forall |index: &'a I| #[trigger] known.requires((index,)),
    ensures segment_index_inventory_rule(installed@, primary, known, accepted),
))]
pub fn index_inventory_accepted<'a, I, P: Fn(&'a I) -> bool, K: Fn(&'a I) -> bool>(
    installed: &'a [I],
    primary: P,
    known: K,
) -> bool {
    let mut found: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= installed.len(),
            forall |index: &'a I| #[trigger] primary.requires((index,)),
            forall |index: &'a I| #[trigger] known.requires((index,)),
            found matches Some(k) ==> k < index && is_primary(installed@, primary, k as int),
            forall|i: int| 0 <= i < index && found != Some(i as usize) ==> #[trigger] is_known(installed@, primary, known, i),
        decreases installed.len() - index,
    ))]
    while index < installed.len() {
        if primary(&installed[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(is_primary(installed@, primary, index as int)); }
            if found.is_some() {
                return false;
            }
            found = Some(index);
        } else if !known(&installed[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(is_foreign(installed@, primary, known, index as int)); }
            return false;
        }
        index += 1;
    }
    found.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexStep {
    Create,
    Installed,
    Refuse,
}

/// An index with the same keys or the same name must be the defined one, and the only one.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires forall |index: &'a I| #[trigger] same.requires((index,)),
        forall |index: &'a I| #[trigger] matches.requires((index,)),
    ensures segment_index_step_rule(installed@, same, matches, step),
))]
pub fn index_step<'a, I, S: Fn(&'a I) -> (bool, bool), M: Fn(&'a I) -> bool>(
    installed: &'a [I],
    same: S,
    matches: M,
) -> IndexStep {
    let mut found: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= installed.len(),
            forall |index: &'a I| #[trigger] same.requires((index,)),
            forall |index: &'a I| #[trigger] matches.requires((index,)),
            found matches Some(k) ==> k < index && index_related(installed@, same, k as int)
                && matches.ensures((&installed@[k as int],), true),
            forall|i: int| 0 <= i < index && found != Some(i as usize) ==> #[trigger] is_unrelated(installed@, same, i),
        decreases installed.len() - index,
    ))]
    while index < installed.len() {
        let (same_keys, same_name) = same(&installed[index]);
        if same_keys || same_name {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(index_related(installed@, same, index as int)); }
            if found.is_some() || !matches(&installed[index]) {
                return IndexStep::Refuse;
            }
            found = Some(index);
        }
        index += 1;
    }
    if found.is_some() {
        IndexStep::Installed
    } else {
        IndexStep::Create
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IndexFlags {
    pub unique: Option<bool>,
    pub sparse: Option<bool>,
    pub hidden: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IndexComparison {
    pub same_keys: bool,
    pub same_name: bool,
    pub same_filter: bool,
    pub same_expiry: bool,
    pub same_collation: bool,
    pub installed: IndexFlags,
    pub defined: IndexFlags,
}

/// An omitted flag means false. Without options there is nothing to compare.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures segment_index_match_rule(compared, matched),
))]
pub fn index_matches(compared: Option<IndexComparison>) -> bool {
    match compared {
        None => false,
        Some(found) => {
            found.same_keys
                && found.same_name
                && found.installed.unique.unwrap_or(false) == found.defined.unique.unwrap_or(false)
                && found.same_filter
                && found.installed.sparse.unwrap_or(false) == found.defined.sparse.unwrap_or(false)
                && found.installed.hidden.unwrap_or(false) == found.defined.hidden.unwrap_or(false)
                && found.same_expiry
                && found.same_collation
        }
    }
}

/// MongoDB omits the unique flag of its primary index.
#[cfg_attr(verus_keep_ghost, verus_spec(unique =>
    ensures segment_primary_unique_rule(reported, unique),
))]
pub fn primary_unique(reported: Option<bool>) -> bool {
    reported.unwrap_or(true)
}

/// An index without a collation equals only the simple collation.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    requires
        (installed is None && defined is Some) ==> simple.requires((defined->0,)),
        (installed is Some && defined is Some) ==> equal.requires((installed->0, defined->0)),
    ensures segment_collation_rule(installed, defined, simple, equal, matched),
))]
pub fn collations_match<'a, C, S: FnOnce(&'a C) -> bool, E: FnOnce(&'a C, &'a C) -> bool>(
    installed: Option<&'a C>,
    defined: Option<&'a C>,
    simple: S,
    equal: E,
) -> bool {
    match (installed, defined) {
        (None, None) => true,
        (None, Some(defined)) => simple(defined),
        (Some(installed), Some(defined)) => equal(installed, defined),
        (Some(_), None) => false,
    }
}
