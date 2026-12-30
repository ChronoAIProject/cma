use crate::{
    checked_descriptor_validity::kind_name_rule,
    checked_snapshot::{registry_bound_rule, value_size_rule},
    descriptor::{descriptor_protection, valid_descriptor_instance},
};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn registered(rows: Seq<&Descriptor>, name: &str) -> bool {
    exists |i: int| 0 <= i < rows.len() && #[trigger] crate::descriptor::descriptor_input(rows[i]).0@ == name@
}

pub open spec fn invalid_edge(rows: Seq<&Descriptor>, row: &Descriptor, index: int) -> bool {
    let (owner, dependencies, _, _, _) = crate::descriptor::descriptor_input(row);
    let name = dependencies[index];
    name@ == owner@ || !registered(rows, name)
}

pub open spec fn duplicate_at(rows: Seq<&Descriptor>, index: int) -> bool {
    crate::descriptor::descriptor_input(rows[index - 1]).0@ == crate::descriptor::descriptor_input(rows[index]).0@
}

pub closed spec fn all_valid_before(rows: Seq<&Descriptor>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> {
        let row = #[trigger] rows[i];
        valid_descriptor_instance(row, true)
            && first_bad_dependency(rows, row, None)
    }
}

pub open spec fn no_duplicates_before(rows: Seq<&Descriptor>, end: int) -> bool {
    forall |i: int| 1 <= i < end ==> !#[trigger] duplicate_at(rows, i)
}

pub open spec fn first_bad_dependency(rows: Seq<&Descriptor>, row: &Descriptor, result: Option<usize>) -> bool {
    let count = crate::descriptor::descriptor_input(row).1.len();
    match result {
        None => forall |i: int| 0 <= i < count ==> !#[trigger] invalid_edge(rows, row, i),
        Some(index) => index < count && invalid_edge(rows, row, index as int)
            && (forall |i: int| 0 <= i < index ==> !#[trigger] invalid_edge(rows, row, i)),
    }
}

pub open spec fn registry_validation(rows: Seq<&Descriptor>, result: Result<(), RegistryRefusal>) -> bool {
    match result {
        Ok(_) => no_duplicates_before(rows, rows.len() as int) && all_valid_before(rows, rows.len() as int),
        Err(RegistryRefusal::Duplicate(index)) => 1 <= index < rows.len()
            && duplicate_at(rows, index as int) && no_duplicates_before(rows, index as int),
        Err(RegistryRefusal::Descriptor(index)) => index < rows.len()
            && no_duplicates_before(rows, rows.len() as int) && all_valid_before(rows, index as int)
            && valid_descriptor_instance(rows[index as int], false),
        Err(RegistryRefusal::Dependency(index, edge)) => index < rows.len()
            && no_duplicates_before(rows, rows.len() as int) && all_valid_before(rows, index as int)
            && valid_descriptor_instance(rows[index as int], true)
            && first_bad_dependency(rows, rows[index as int], Some(edge)),
    }
}

pub open spec fn dependency_bytes(dependencies: Seq<&str>, count: int) -> int
    decreases count
{
    if count <= 0 { 0 } else {
        dependency_bytes(dependencies, count - 1) + dependencies[count - 1].spec_bytes().len() + 3
    }
}

pub open spec fn measured(bytes: Option<usize>, exact: int) -> bool {
    &&& 0 <= exact
    &&& match bytes {
        Some(value) => value as int == exact,
        None => exact > usize::MAX,
    }
}

pub open spec fn dependency_lengths(dependencies: Seq<&str>, bound: Option<usize>) -> bool {
    measured(bound, dependency_bytes(dependencies, dependencies.len() as int))
}

pub open spec fn estimate_kind(kind: crate::descriptor::Kind) -> ValueSize {
    if kind is HttpOrigin { ValueSize::Origin }
    else if kind is HttpOriginList { ValueSize::OriginList }
    else { ValueSize::Other }
}

pub open spec fn estimated_row(row: &Descriptor, bound: Option<usize>) -> bool {
    let (name, dependencies, _, _, _) = crate::descriptor::descriptor_input(row);
    exists |tag: &str, value: usize| {
        &&& #[trigger] kind_name_rule(crate::descriptor::protection_input(row).0, tag)
        &&& #[trigger] value_size_rule(
            descriptor_protection(row, true),
            estimate_kind(crate::descriptor::protection_input(row).0),
            value,
        )
        &&& measured(bound, 210 + 2 * name.spec_bytes().len() + tag.spec_bytes().len()
            + value + dependency_bytes(dependencies, dependencies.len() as int))
    }
}

pub open spec fn collected_sizes(rows: Seq<&Descriptor>, sizes: Seq<usize>) -> bool {
    &&& sizes.len() == rows.len()
    &&& forall |i: int| 0 <= i < rows.len() ==> #[trigger] estimated_row(rows[i], Some(sizes[i]))
}

pub open spec fn collected_budget(rows: Seq<&Descriptor>, budget: Option<usize>) -> bool {
    exists |sizes: Seq<usize>| #[trigger] registry_bound_rule(sizes, budget) && collected_sizes(rows, sizes)
}

pub open spec fn registry_estimate(rows: Seq<&Descriptor>, result: Result<usize, EncodeError>) -> bool {
    match result {
        Ok(total) => collected_budget(rows, Some(total)),
        Err(EncodeError::RegistryTooLarge) => collected_budget(rows, None)
            || (exists |i: int| 0 <= i < rows.len() && #[trigger] estimated_row(rows[i], None)),
        _ => false,
    }
}

pub open spec fn checked_registry_estimate(
    rows: Seq<&Descriptor>, result: Result<usize, EncodeError>,
) -> bool {
    if result == Err(EncodeError::InvalidRegistry) {
        exists |refusal: RegistryRefusal| #[trigger] registry_validation(rows, Err(refusal))
    } else {
        registry_validation(rows, Ok(())) && registry_estimate(rows, result)
    }
}

}
