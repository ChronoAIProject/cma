use crate::{
    descriptor::{
        descriptor_fields, is_protected, kind_name, validate_descriptor, Descriptor, Kind,
    },
    snapshot_rules::{self, ValueSize},
    EncodeError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("registry_rows_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[allow(
    dead_code,
    reason = "The public registry error omits the validated refusal position"
)]
pub enum RegistryRefusal {
    Duplicate(usize),
    Descriptor(usize),
    Dependency(usize, usize),
}

// Rule — Look up the exact name among all collected descriptors.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures found == registered(rows@, name)))]
pub fn contains_name(rows: &[&Descriptor], name: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] crate::descriptor::descriptor_input(rows@[i]).0@ != name@,
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if descriptor_fields(rows[index]).name == name {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Locate the first self edge or dependency missing from the collected registry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_bad_dependency(rows@, row, result)))]
pub fn validate_dependencies(rows: &[&Descriptor], row: &Descriptor) -> Option<usize> {
    let mut index = 0;
    let fields = descriptor_fields(row);
    let dependencies = fields.dependencies;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= dependencies.len(),
            dependencies@ =~= crate::descriptor::descriptor_input(row).1,
            fields.name == crate::descriptor::descriptor_input(row).0,
            forall |i: int| 0 <= i < index ==> !#[trigger] invalid_edge(rows@, row, i),
        decreases dependencies.len() - index
    ))]
    while index < dependencies.len() {
        let name = dependencies[index];
        let allowed =
            snapshot_rules::dependency_allowed(name == fields.name, contains_name(rows, name));
        #[cfg(verus_keep_ghost)]
        include!("registry_edge_proof_spec.rs");
        if !allowed {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — On name-sorted input, detect duplicates before checking descriptor and edge validity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures registry_validation(rows@, result)))]
pub fn validate_sorted(rows: &[&Descriptor]) -> Result<(), RegistryRefusal> {
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= index <= rows.len() + 1,
            forall |i: int| 1 <= i < index && i < rows.len() ==> !#[trigger] duplicate_at(rows@, i),
        decreases rows.len() + 1 - index
    ))]
    while index < rows.len() {
        let distinct =
            descriptor_fields(rows[index - 1]).name != descriptor_fields(rows[index]).name;
        if !snapshot_rules::registry_names_distinct(distinct as usize + 1, 2) {
            return Err(RegistryRefusal::Duplicate(index));
        }
        index += 1;
    }

    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            no_duplicates_before(rows@, rows.len() as int),
            all_valid_before(rows@, index as int),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let row = rows[index];
        if !validate_descriptor(row) {
            return Err(RegistryRefusal::Descriptor(index));
        }
        if let Some(dependency) = validate_dependencies(rows, row) {
            return Err(RegistryRefusal::Dependency(index, dependency));
        }
        index += 1;
    }
    Ok(())
}

// Rule — Count every original dependency's UTF-8 bytes and its three framing bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures dependency_lengths(dependencies@, bound)))]
pub fn dependency_bound(dependencies: &[&str]) -> Option<usize> {
    let mut index = 0;
    let mut total = Some(0usize);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= dependencies.len(),
            measured(total, dependency_bytes(dependencies@, index as int)),
        decreases dependencies.len() - index
    ))]
    while index < dependencies.len() {
        #[cfg(verus_keep_ghost)]
        include!("registry_dependency_step_spec.rs");
        if let Some(previous) = total {
            let name_bytes = dependencies[index].as_bytes();
            total = match snapshot_rules::add_registry_row(previous, name_bytes.len()) {
                Some(bytes) => snapshot_rules::add_registry_row(bytes, 3),
                None => None,
            };
        }
        index += 1;
    }
    total
}

// Rule — Use the original descriptor name, kind, value allowance and every dependency length.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures estimated_row(descriptor, bound)))]
pub fn row_bound(descriptor: &Descriptor) -> Option<usize> {
    let fields = descriptor_fields(descriptor);
    let kind = match fields.kind {
        Kind::HttpOrigin => ValueSize::Origin,
        Kind::HttpOriginList => ValueSize::OriginList,
        _ => ValueSize::Other,
    };
    let value = snapshot_rules::row_value_bound(is_protected(descriptor), kind);
    let dependency_size = dependency_bound(fields.dependencies);
    let tag = kind_name(fields.kind);
    let name_bytes = fields.name.as_bytes();
    let tag_bytes = tag.as_bytes();
    let bound = match dependency_size {
        Some(dependencies) => snapshot_rules::complete_row_bound(
            name_bytes.len(),
            tag_bytes.len(),
            value,
            dependencies,
        ),
        None => None,
    };
    #[cfg(verus_keep_ghost)]
    include!("registry_row_estimate_spec.rs");
    bound
}

// Rule — Measure the complete sequence of descriptors before applying the total budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures registry_estimate(rows@, result)))]
pub fn snapshot_bound(rows: &[&Descriptor]) -> Result<usize, EncodeError> {
    let mut sizes = Vec::with_capacity(rows.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            sizes@.len() == index,
            forall |i: int| 0 <= i < index ==> estimated_row(rows@[i], Some(#[trigger] sizes@[i])),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let Some(size) = row_bound(rows[index]) else {
            return Err(EncodeError::RegistryTooLarge);
        };
        sizes.push(size);
        index += 1;
    }
    let budget = snapshot_rules::complete_registry_bound(&sizes);
    #[cfg(verus_keep_ghost)]
    include!("registry_estimate_proof_spec.rs");
    match budget {
        Some(total) => Ok(total),
        None => Err(EncodeError::RegistryTooLarge),
    }
}

// Rule — Refuse an invalid registry before evaluating its ordered rows against the budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_registry_estimate(rows@, result)))]
pub fn checked_registry_bound(rows: &[&Descriptor]) -> Result<usize, EncodeError> {
    if validate_sorted(rows).is_err() {
        return Err(EncodeError::InvalidRegistry);
    }
    snapshot_bound(rows)
}
