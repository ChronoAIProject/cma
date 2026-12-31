use crate::{
    checked_descriptor_validity::kind_name_rule,
    descriptor::descriptor_effect,
    checked_observation::{origin_fields_rule, state_fields_rule},
    observation_rules::OriginFields,
};

verus! {

pub open spec fn publication_row(descriptor: &Descriptor, evidence: Observed, row: &Row) -> bool {
    let (name, dependencies, _, _, _) = crate::descriptor::descriptor_input(descriptor);
    let (kind, _) = crate::descriptor::protection_input(descriptor);
    let secret = crate::descriptor::descriptor_protection(descriptor, true);
    let must_redact = secret || (evidence.state is Effective && evidence.value is None);
    &&& row.name == name
    &&& kind_name_rule(if secret { Kind::Protected } else { kind }, row.kind)
    &&& state_fields_rule(evidence.state, (row.state, row.reason))
    &&& origin_fields_rule(evidence.origin, OriginFields {
        source: row.source,
        via: row.via,
        bundle: row.bundle,
    })
    &&& row.depends_on@ == dependencies
    &&& row.effect == descriptor_effect(descriptor)
    &&& row.container == (kind is Bundle)
    &&& row.protected == secret
    &&& row.redacted == must_redact
    &&& match row.value {
        RowValue::Redacted(text) => must_redact && text@ == "[REDACTED]"@,
        RowValue::Original(value) => !must_redact && value == evidence.value.unwrap_or(PublicValue::Null),
    }
}

pub open spec fn unresolved_prefix(rows: Seq<Row>, count: int) -> Seq<&'static str>
    decreases count
{
    if count <= 0 {
        Seq::empty()
    } else {
        let row = rows[count - 1];
        let names = unresolved_prefix(rows, count - 1);
        if !row.protected && (row.state@ == "deferred"@ || row.redacted) {
            names.push(row.name)
        } else {
            names
        }
    }
}

pub open spec fn unresolved_names(rows: Seq<Row>, names: Seq<&'static str>) -> bool {
    names =~= unresolved_prefix(rows, rows.len() as int)
}

}


verus! {
impl vstd::std_specs::cmp::PartialEqSpecImpl for Reason {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { *self == *other }
}

impl vstd::std_specs::cmp::PartialEqSpecImpl for State {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { *self == *other }
}

impl vstd::std_specs::cmp::PartialEqSpecImpl for BundleId {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { *self == *other }
}

impl vstd::std_specs::cmp::PartialEqSpecImpl for Origin {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { *self == *other }
}


pub open spec fn row_value_wire_rule(value: &RowValue, wire: RowValueWire) -> bool {
    match (value, wire) {
        (RowValue::Redacted(original), RowValueWire::Redacted(actual)) => original@ == actual@,
        (RowValue::Original(original), RowValueWire::Original(actual)) => original == actual,
        _ => false,
    }
}

}
