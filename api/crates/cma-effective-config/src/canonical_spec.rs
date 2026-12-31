pub mod checked_canonical {
    pub use crate::canonical::*;
    pub use crate::observation::{collect_unresolved, publication_row, unresolved_names, unresolved_prefix, Observed, Row, RowValue};
    pub use crate::observation::{row_value_wire, row_value_wire_rule, RowValueWire};
    pub use crate::redaction::PublicValue;
    pub use crate::registry_rows::*;
    use vstd::prelude::*;

    verus! {

    pub open spec fn hash_domain_rule(domain: HashDomain, name: &'static str) -> bool {
        (domain == HashDomain::Effective && name@ == "cma-effective-config"@)
            || (domain == HashDomain::Inventory && name@ == "cma-config-inventory"@)
            || (domain == HashDomain::Registry && name@ == "cma-config-registry"@)
    }

    }
}
