use cma_core_store::credential_issuance::{
    admission_rules::IssuingOperation, issued_rules::*, IssuanceIdentity, IssuanceState,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn check_rollback_reads_mint() {
    let revive = RolledBackRevive {
        kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::FencingRollback, same_sandbox: true,
        generations: (2, Some(2)), managed: true,
    };
    let own = rollback_reads_mint(revive);
    let create = rollback_reads_mint(RolledBackRevive { kind: MajorOpKind::ProvisionSandbox, ..revive });
    let running = rollback_reads_mint(RolledBackRevive { phase: OpExecPhase::Executing, ..revive });
    assert(own && !create && !running);
    let foreign = rollback_reads_mint(RolledBackRevive { same_sandbox: false, ..revive });
    let skipped = rollback_reads_mint(RolledBackRevive { generations: (2, Some(3)), ..revive });
    let last = rollback_reads_mint(RolledBackRevive { generations: (2, None), ..revive });
    let supplied = rollback_reads_mint(RolledBackRevive { managed: false, ..revive });
    assert(!foreign && !skipped && !last && !supplied); // checks rollback_reads_mint_rule with check_rollback_reads_mint in issued_credentials::only_the_rollback_of_a_revive_reads_its_credential
}

fn check_revived_mint(name: &str, other: &str, identity: &IssuanceIdentity)
    requires other@ != name@, identity is Prepared,
{
    let mint = StoredMint {
        sandboxes: (name, name), owners: (name, name), generations: (2, 2), operations: (name, name),
        fences: (4, 4), identity, state: IssuanceState::Unknown,
    };
    let unknown = revived_mint(mint);
    let accepted = revived_mint(StoredMint { state: IssuanceState::Accepted, ..mint });
    let older = revived_mint(StoredMint { generations: (1, 2), operations: (other, name), ..mint });
    assert(unknown is Unknown && accepted is Accepted && older is NoDispatch);
    let sandbox = revived_mint(StoredMint { sandboxes: (name, other), ..mint });
    let owner = revived_mint(StoredMint { owners: (name, other), generations: (1, 2), ..mint });
    let ahead = revived_mint(StoredMint { generations: (3, 2), ..mint });
    let operation = revived_mint(StoredMint { operations: (name, other), ..mint });
    let fence = revived_mint(StoredMint { fences: (4, 5), ..mint });
    assert(sandbox is Conflict && owner is Conflict && ahead is Conflict && operation is Conflict && fence is Conflict);
    if let (IssuanceIdentity::Prepared { provider_identity: provider, request_digest: request },
        RevivedMint::Unknown { provider_identity, request_digest },
        RevivedMint::Accepted { provider_identity: issuer }) = (identity, unknown, accepted) {
        assert(*provider_identity == *provider && *request_digest == *request && *issuer == *provider); // checks revived_mint_rule with check_revived_mint in issued_credentials::a_revive_revokes_only_its_own_issuance
    }
}

fn check_sealed_mint_named(name: &str, other: &str)
    requires other@ != name@,
{
    let sealed = SealedMint {
        sandboxes: (name, name), owners: (name, name), generations: (2, 2), same_source: true, key_valid: true,
    };
    let own = sealed_mint_named(sealed);
    let sandbox = sealed_mint_named(SealedMint { sandboxes: (other, name), ..sealed });
    let owner = sealed_mint_named(SealedMint { owners: (other, name), ..sealed });
    assert(own && !sandbox && !owner);
    let generation = sealed_mint_named(SealedMint { generations: (3, 2), ..sealed });
    let negative = sealed_mint_named(SealedMint { generations: (-1, u64::MAX), ..sealed });
    let source = sealed_mint_named(SealedMint { same_source: false, ..sealed });
    let malformed = sealed_mint_named(SealedMint { key_valid: false, ..sealed });
    assert(!generation && !negative && !source && !malformed); // checks sealed_mint_named_rule with check_sealed_mint_named in issued_credentials::a_revive_names_only_its_own_key
}

fn check_create_reads_mint(same: bool) {
    let create = IssuingOperation::Create {
        kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::Executing, same_sandbox: same, pending: false,
    };
    let own = create_reads_mint(create, 1, true);
    let supplied = create_reads_mint(create, 1, false);
    let second = create_reads_mint(create, 2, true);
    assert(own == same && !supplied && !second); // checks create_reads_mint_rule with check_create_reads_mint in issued_credentials::only_an_executing_create_reads_its_credential
}

fn check_created_mint(name: &str, other: &str, identity: &IssuanceIdentity)
    requires other@ != name@, identity is Prepared,
{
    let mint = StoredMint {
        sandboxes: (name, name), owners: (name, name), generations: (1, 1), operations: (name, name),
        fences: (4, 4), identity, state: IssuanceState::Accepted,
    };
    let own = created_mint(mint);
    let unanswered = created_mint(StoredMint { state: IssuanceState::Unknown, ..mint });
    let sandbox = created_mint(StoredMint { sandboxes: (name, other), ..mint });
    let owner = created_mint(StoredMint { owners: (name, other), ..mint });
    assert(own is Some && unanswered is None && sandbox is None && owner is None);
    let generation = created_mint(StoredMint { generations: (1, 2), ..mint });
    let operation = created_mint(StoredMint { operations: (name, other), ..mint });
    let fence = created_mint(StoredMint { fences: (4, 5), ..mint });
    assert(generation is None && operation is None && fence is None);
    if let (IssuanceIdentity::Prepared { provider_identity, request_digest }, Some((provider, request))) = (identity, own) {
        assert(*provider == *provider_identity && *request == *request_digest); // checks created_mint_rule with check_created_mint in issued_credentials::a_create_names_only_its_accepted_request
    }
}

fn check_opened_mint_published(name: &str, other: &str)
    requires other@ != name@,
{
    let opened = OpenedMint {
        sandboxes: (name, name), owners: (name, name), same_source: true, same_authority: true, fits_connection: true,
    };
    let own = opened_mint_published(opened);
    let sandbox = opened_mint_published(OpenedMint { sandboxes: (other, name), ..opened });
    let owner = opened_mint_published(OpenedMint { owners: (other, name), ..opened });
    assert(own && !sandbox && !owner);
    let source = opened_mint_published(OpenedMint { same_source: false, ..opened });
    let authority = opened_mint_published(OpenedMint { same_authority: false, ..opened });
    let rerouted = opened_mint_published(OpenedMint { fits_connection: false, ..opened });
    assert(!source && !authority && !rerouted); // checks opened_mint_published_rule with check_opened_mint_published in issued_credentials::a_create_publishes_only_its_stored_credential
}

}
