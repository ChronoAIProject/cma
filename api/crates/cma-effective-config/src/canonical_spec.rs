pub mod checked_canonical {
    pub use crate::canonical::{domain_name, HashDomain};
    use vstd::prelude::*;

    verus! {

    pub open spec fn hash_domain_rule(domain: HashDomain, name: &'static str) -> bool {
        (domain == HashDomain::Effective && name@ == "cma-effective-config"@)
            || (domain == HashDomain::Inventory && name@ == "cma-config-inventory"@)
            || (domain == HashDomain::Registry && name@ == "cma-config-registry"@)
    }

    }
}
