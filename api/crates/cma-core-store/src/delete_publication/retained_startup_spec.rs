verus! {

pub open spec fn offline_startup_provenance_rule(
    provenance: PurgeProvenance<'_>, sandbox: &str, workspace: &str, home: &str, valid: bool,
) -> bool {
    let binding = match provenance.workspace {
        Some(value) => value@ == workspace@,
        None => false,
    };
    valid == (binding
        && (provenance.origin_fence, provenance.sandbox@, provenance.home@) == (1u64, sandbox@, home@)
        && provenance.generation >= 1 && provenance.boot@.len() >= 1)
}

}
