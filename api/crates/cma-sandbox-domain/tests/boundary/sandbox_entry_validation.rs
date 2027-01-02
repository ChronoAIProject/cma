use cma_sandbox_domain::{
    sandbox_entry_validation::{sandbox_entry_header, SandboxEntryRefusal},
    sandbox_validation::SandboxHeaderRefusal,
    status::SandboxStatus::Active,
};

#[test]
fn sandbox_entry_preserves_optional_execution_before_header() {
    assert_eq!(
        sandbox_entry_header::<()>(Some((0, 1, 1)), "", 0, 17, 0, Active, None),
        Err(SandboxEntryRefusal::Execution),
    );
    assert_eq!(
        sandbox_entry_header::<()>(None, "", 0, 17, 0, Active, None),
        Err(SandboxEntryRefusal::Header(SandboxHeaderRefusal::Name)),
    );
    assert_eq!(
        sandbox_entry_header::<()>(
            Some((600, 1_800, 1_000)),
            "sandbox",
            16,
            16,
            1,
            Active,
            None
        ),
        Ok(()),
    );
}
