use crate::{
    checked_descriptor_validity::kind_name_rule,
    checked_observation::visibility_rule, descriptor::descriptor_protection,
};

use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn written(sink: &ByteSink) -> Seq<u8> {
    sink.0@
}

pub open spec fn appended(before: Seq<u8>, after: Seq<u8>, bytes: Seq<u8>) -> bool {
    after =~= before + bytes
}


pub open spec fn domain_bytes(domain: HashDomain) -> Seq<u8> {
    match domain {
        HashDomain::Effective => "cma-effective-config".spec_bytes(),
        HashDomain::Inventory => "cma-config-inventory".spec_bytes(),
        HashDomain::Registry => "cma-config-registry".spec_bytes(),
    }
}

pub open spec fn encoded_stream(
    before: Seq<u8>, after: Seq<u8>, domain: HashDomain, service: Seq<u8>, payload: Seq<u8>,
) -> bool {
    after =~= before + b"[\""@ + domain_bytes(domain) + b"\",1,"@ + service + b","@ + payload + b"]"@
}

pub open spec fn canonical_tuple<T>(
    domain: HashDomain, service: Service, value: T, input: HashInput<T>,
) -> bool {
    &&& input.0 == domain
    &&& input.1 == service
    &&& input.2 == value
}

pub open spec fn effective_row(row: Row) -> bool {
    row.state@ == "effective"@ && !row.redacted && !row.container
}

pub open spec fn effective_entry(row: Row) -> (&'static str, &'static str, RowValue) {
    (row.name, row.kind, row.value)
}

pub open spec fn selected_entries(rows: Seq<Row>, count: int) -> Seq<(&'static str, &'static str, RowValue)>
    decreases count
{
    if count <= 0 {
        Seq::empty()
    } else {
        let row = rows[count - 1];
        let entries = selected_entries(rows, count - 1);
        if effective_row(row) { entries.push(effective_entry(row)) } else { entries }
    }
}

pub open spec fn effective_prefix(
    rows: Seq<Row>, count: int, entries: Seq<EffectiveEntry<'_>>,
) -> bool {
    &&& entries.len() == selected_entries(rows, count).len()
    &&& forall |i: int| 0 <= i < entries.len() ==> {
        let entry = #[trigger] entries[i];
        (entry.0, entry.1, *entry.2) == selected_entries(rows, count)[i]
    }
}

pub open spec fn effective_entries(rows: Seq<Row>, entries: Seq<EffectiveEntry<'_>>) -> bool {
    effective_prefix(rows, rows.len() as int, entries)
}

pub open spec fn registry_entry(row: &Descriptor, entry: RegistryEntry) -> bool {
    let (name, dependencies, labels, phase, reason) = crate::descriptor::descriptor_input(row);
    let (kind, _) = crate::descriptor::protection_input(row);
    &&& entry.0 == name
    &&& kind_name_rule(kind, entry.1)
    &&& visibility_rule(descriptor_protection(row, true), entry.2)
    &&& entry.3 == phase
    &&& entry.4 == crate::descriptor::descriptor_scope(row)
    &&& entry.5@ == dependencies
    &&& entry.6 == 1
    &&& entry.7 == crate::descriptor::descriptor_effect(row)
    &&& entry.8@ == labels
    &&& entry.9 == reason
}

pub open spec fn registry_entries(rows: Seq<&Descriptor>, entries: Seq<RegistryEntry>) -> bool {
    &&& rows.len() == entries.len()
    &&& forall |i: int| 0 <= i < rows.len() ==> registry_entry(rows[i], #[trigger] entries[i])
}

pub open spec fn effective_digest_input(
    service: Service, rows: Seq<Row>, input: HashInput<Vec<EffectiveEntry<'_>>>,
) -> bool {
    canonical_tuple(HashDomain::Effective, service, input.2, input) && effective_entries(rows, input.2@)
}

pub open spec fn inventory_digest_input(service: Service, rows: &[Row], input: HashInput<&[Row]>) -> bool {
    canonical_tuple(HashDomain::Inventory, service, rows, input)
}

pub open spec fn registry_digest_input(
    service: Service, descriptors: Seq<&Descriptor>, input: HashInput<Vec<RegistryEntry>>,
) -> bool {
    canonical_tuple(HashDomain::Registry, service, input.2, input) && registry_entries(descriptors, input.2@)
}

}
