use cma_sandbox_domain::{
    sandbox_entry_validation::*,
    sandbox_validation::SandboxHeaderRefusal,
    status::SandboxStatus,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_sandbox_entry_header(execution: Option<(u64, u64, u32)>, name: &str, status: SandboxStatus) {
    let result = sandbox_entry_header::<u8>(execution, name, 4, 4, 1, status, None);
    assert((execution matches Some((0, _, _))) ==> (result matches Err(SandboxEntryRefusal::Execution))); // checks sandbox_entry_header_result with check_sandbox_entry_header in sandbox_entry_validation::sandbox_entry_preserves_optional_execution_before_header
    assert(execution is None && name.spec_bytes().len() > 64
        ==> (result matches Err(SandboxEntryRefusal::Header(SandboxHeaderRefusal::Name))));
}

}
