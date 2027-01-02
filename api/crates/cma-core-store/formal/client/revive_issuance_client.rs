use cma_core_store::retained_provider_readback::revive_issuance_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn check_rollback_reads_mint() {
    let revive = RolledBackRevive {
        kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::FencingRollback,
        sandboxes: ("sbx_one", "sbx_one"), generations: (1, 2), source: IssuedCredentialSource::Managed,
    };
    let own = rollback_reads_mint(revive);
    let create = rollback_reads_mint(RolledBackRevive { kind: MajorOpKind::ProvisionSandbox, ..revive });
    let running = rollback_reads_mint(RolledBackRevive { phase: OpExecPhase::Executing, ..revive });
    assert(own && !create && !running);
    let foreign = rollback_reads_mint(RolledBackRevive { sandboxes: ("sbx_two", "sbx_one"), ..revive });
    let skipped = rollback_reads_mint(RolledBackRevive { generations: (1, 3), ..revive });
    let overflow = rollback_reads_mint(RolledBackRevive { generations: (u64::MAX, 0), ..revive });
    let highest = rollback_reads_mint(RolledBackRevive { generations: (u64::MAX - 1, u64::MAX), ..revive });
    let supplied = rollback_reads_mint(RolledBackRevive { source: IssuedCredentialSource::Provided("provided"), ..revive });
    let binding = rollback_reads_mint(RolledBackRevive { source: IssuedCredentialSource::Binding { id: "binding", tool_endpoint: None }, ..revive });
    let connected = rollback_reads_mint(RolledBackRevive {
        source: IssuedCredentialSource::ManagedConnection {
            service: "source-control", connection: "connection", access: IssuedRepositoryAccess::PrivateRead, repository: "owner/project",
        }, ..revive
    });
    assert(!foreign && !skipped && !overflow && highest && !supplied && !binding && connected); // checks rollback_reads_mint_rule with check_rollback_reads_mint in revive_issuance::only_the_rollback_of_a_revive_reads_its_credential
}

fn check_issued_row(row: u64, missing: u64) {
    let found = issued_row(Some(row), missing);
    let absent = issued_row(None::<u64>, missing);
    assert(found == Ok(row) && absent == Err(missing)); // checks issued_row_rule with check_issued_row in revive_issuance::a_revive_reads_a_key_only_for_its_accepted_issuance
}

fn check_after_revive_issuance(name: &str, other: &str, provider: &String, request: &String)
    requires name@ != other@,
{
    let mint = StoredReviveMint {
        sandboxes: (name, name), owners: (name, name), generations: (2, 2),
        operations: (name, name), fences: (4, 4), request: Some((provider, request)), accepted: true,
    };
    let accepted = after_revive_issuance(Some(mint), true, None);
    let foreign = after_revive_issuance(Some(StoredReviveMint { operations: (other, name), ..mint }), false, None);
    let older = after_revive_issuance(Some(StoredReviveMint { generations: (1, 2), operations: (other, name), ..mint }), true, Some(1));
    let pending = after_revive_issuance(Some(StoredReviveMint { accepted: false, ..mint }), false, None);
    let absent = after_revive_issuance(None, false, None);
    let zero = after_revive_issuance(None, true, Some(0));
    let malformed = after_revive_issuance(None, true, None);
    let reserved = after_revive_issuance(None, true, Some(1));
    let ghost from_issuance = accepted is ReadCredential && foreign is Conflict && older is NoDispatch && pending is Unknown;
    let ghost from_counter = absent is NoDispatch && zero is NoDispatch && malformed is Conflict && reserved is Conflict;
    assert(from_issuance && from_counter); // checks after_revive_issuance_rule with check_after_revive_issuance in revive_issuance::a_revive_reads_a_key_only_for_its_accepted_issuance
    if let (ReviveIssuanceAction::Unknown { operation, provider_identity, request_digest },
        ReviveIssuanceAction::ReadCredential { provider_identity: issuer }) = (pending, accepted) {
        assert(operation@ == name@ && *provider_identity == *provider && *request_digest == *request && *issuer == *provider);
    }
}

fn check_sealed_mint_custody(name: &str, other: &str)
    requires name@ != other@,
{
    let source = IssuedCredentialSource::ManagedConnection {
        service: name, connection: name, access: IssuedRepositoryAccess::PublicWrite, repository: name,
    };
    let alternate = IssuedCredentialSource::ManagedConnection {
        service: name, connection: other, access: IssuedRepositoryAccess::PublicWrite, repository: name,
    };
    let exact = sealed_mint_custody((name, name), (name, name), (2, 2), (source, source), true);
    let wrong = sealed_mint_custody((name, name), (name, name), (2, 2), (source, alternate), true);
    let wrong_kind = sealed_mint_custody((name, name), (name, name), (2, 2), (source, IssuedCredentialSource::Managed), true);
    let valid_without_endpoint = IssuedCredentialSource::Binding { id: name, tool_endpoint: None };
    let supplied_endpoint = IssuedCredentialSource::Binding { id: name, tool_endpoint: Some(other) };
    let changed_endpoint = sealed_mint_custody((name, name), (name, name), (2, 2), (valid_without_endpoint, supplied_endpoint), true);
    let bad_key = sealed_mint_custody((name, name), (name, name), (2, 2), (source, source), false);
    assert(exact && !wrong && !wrong_kind && !changed_endpoint && !bad_key); // checks sealed_mint_custody_rule with check_sealed_mint_custody in revive_issuance::a_revive_checks_every_stored_source_field
}

}
