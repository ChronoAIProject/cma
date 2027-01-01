use cma_core_store::outbox_debt_storage::SealedCredentialTargetAuthority;
use cma_sandbox_domain::outbox_debt::CredentialTarget;
use cma_core_store::credential_issuance::{IssuanceIdentity, IssuanceState};
use cma_core_store::retired_credentials::settlement_rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::CompensationDebtKind;
use vstd::prelude::*;

verus! {

fn check_retired_parent(name: &str, other: &str)
    requires other@ != name@,
{
    let parent = RetiredParent {
        sandboxes: (name, name), owners: (name, name), status: SandboxStatus::Retired, managed: true, named: true,
    };
    let retired = retired_parent_settles(parent);
    let retiring = retired_parent_settles(RetiredParent { status: SandboxStatus::Retiring, ..parent });
    let active = retired_parent_settles(RetiredParent { status: SandboxStatus::Active, ..parent });
    assert(retired && retiring && !active);
    let sandbox = retired_parent_settles(RetiredParent { sandboxes: (name, other), ..parent });
    let owner = retired_parent_settles(RetiredParent { owners: (name, other), ..parent });
    let supplied = retired_parent_settles(RetiredParent { managed: false, ..parent });
    let empty = retired_parent_settles(RetiredParent { named: false, ..parent });
    assert(!sandbox && !owner && !supplied && !empty); // checks retired_parent_rule with check_retired_parent in retired_settlement::only_a_retired_managed_sandbox_settles_its_debt
}

fn check_retired_issuance(name: &str, other: &str)
    requires other@ != name@,
{
    let own = retired_issuance_belongs((name, name), (other, other));
    let sandbox = retired_issuance_belongs((name, other), (other, other));
    let owner = retired_issuance_belongs((name, name), (other, name));
    assert(own && !sandbox && !owner); // checks retired_issuance_rule with check_retired_issuance in retired_settlement::an_issuance_of_another_sandbox_settles_nothing
}

fn check_retired_generation_of_a_key(issuer: &str, other: &str, identity: &IssuanceIdentity)
    requires
        other@ != issuer@,
        *identity matches IssuanceIdentity::Prepared { provider_identity, .. } && provider_identity@ == issuer@,
{
    let key = RetiredTarget::Key { issuer, valid: true };
    let recorded = RecordedMint { operation: issuer, generation: 7, identity, state: IssuanceState::Accepted, same_grant: true };
    let accepted = retired_generation(key, None, Some(recorded));
    let missing = retired_generation(key, None, None);
    let unknown = retired_generation(key, None, Some(RecordedMint { state: IssuanceState::Unknown, ..recorded }));
    let foreign = retired_generation(RetiredTarget::Key { issuer: other, valid: true }, None, Some(recorded));
    let malformed = retired_generation(RetiredTarget::Key { issuer, valid: false }, None, Some(recorded));
    assert(accepted == RetiredGeneration::Known(Some(7)) && missing == RetiredGeneration::Known(None));
    assert(unknown == RetiredGeneration::Known(None) && foreign == RetiredGeneration::Known(None) && malformed is Refused);
}

fn check_retired_generation_of_a_request(
    issuer: &str, operation: &str, digest: &str, other: &str, identity: &IssuanceIdentity, legacy: &IssuanceIdentity,
)
    requires
        other@ != operation@, other@ != digest@, other@ != issuer@,
        *identity matches IssuanceIdentity::Prepared { provider_identity, request_digest }
            && provider_identity@ == issuer@ && request_digest@ == digest@,
        *legacy is LegacyUnobserved,
{
    let key = RetiredTarget::Key { issuer, valid: true };
    let mint = RetiredTarget::Mint { operation, issuer, digest };
    let sealed = Some(SealedMint { operation, digest, generation: 7 });
    let recorded = RecordedMint { operation, generation: 7, identity, state: IssuanceState::Unknown, same_grant: true };
    let agreed = retired_generation(key, sealed, Some(recorded));
    let gone = retired_generation(mint, sealed, None);
    let later = retired_generation(mint, sealed, Some(RecordedMint { operation: other, generation: 8, ..recorded }));
    let unsealed = retired_generation(mint, None, Some(recorded));
    assert(agreed == RetiredGeneration::Known(Some(7)) && gone == RetiredGeneration::Known(Some(7)));
    assert(later == RetiredGeneration::Known(Some(7)) && unsealed == RetiredGeneration::Known(None));
    let operation_changed = retired_generation(key, sealed, Some(RecordedMint { operation: other, ..recorded }));
    let generation_changed = retired_generation(key, sealed, Some(RecordedMint { generation: 8, ..recorded }));
    let grant_changed = retired_generation(key, sealed, Some(RecordedMint { same_grant: false, ..recorded }));
    let unobserved = retired_generation(key, sealed, Some(RecordedMint { identity: legacy, ..recorded }));
    assert(operation_changed is Refused && generation_changed is Refused && grant_changed is Refused && unobserved is Refused);
    let digest_changed = retired_generation(key, Some(SealedMint { operation, digest: other, generation: 7 }), Some(recorded));
    let request_changed = retired_generation(RetiredTarget::Mint { operation, issuer, digest: other }, None, Some(recorded));
    let issuer_changed = retired_generation(RetiredTarget::Mint { operation, issuer: other, digest }, None, Some(recorded));
    assert(digest_changed is Refused && request_changed is Refused && issuer_changed is Refused); // checks retired_generation_rule with check_retired_generation_of_a_request in retired_settlement::a_recorded_request_has_to_agree_with_the_stored_issuance
}

fn check_accepted_generation(issuer: &str, other: &str, identity: &IssuanceIdentity)
    requires
        other@ != issuer@,
        *identity matches IssuanceIdentity::Prepared { provider_identity, .. } && provider_identity@ == issuer@,
{
    let recorded = RecordedMint { operation: issuer, generation: 7, identity, state: IssuanceState::Accepted, same_grant: true };
    let own = accepted_generation(issuer, Some(recorded));
    let foreign = accepted_generation(other, Some(recorded));
    let unknown = accepted_generation(issuer, Some(RecordedMint { state: IssuanceState::Unknown, ..recorded }));
    let missing = accepted_generation(issuer, None);
    assert(own == Some(7u64) && foreign is None && unknown is None && missing is None); // checks accepted_generation_rule with check_accepted_generation in retired_settlement::only_an_accepted_issuance_of_the_issuer_names_a_generation
}

fn check_names_recorded(operation: &str, other: &str, identity: &IssuanceIdentity)
    requires other@ != operation@,
{
    let recorded = RecordedMint { operation, generation: 7, identity, state: IssuanceState::Accepted, same_grant: true };
    let request = names_recorded(Some((operation, other)), None, recorded);
    let sealed = names_recorded(None, Some(SealedMint { operation, digest: other, generation: 8 }), recorded);
    let generation = names_recorded(None, Some(SealedMint { operation: other, digest: other, generation: 7 }), recorded);
    let later = names_recorded(Some((other, operation)), Some(SealedMint { operation: other, digest: other, generation: 8 }), recorded);
    let nothing = names_recorded(None, None, recorded);
    assert(request && sealed && generation && !later && !nothing); // checks names_recorded_rule with check_names_recorded in retired_settlement::an_issuance_is_named_by_its_request_or_its_generation
}

fn check_agrees_with_recorded(issuer: &str, operation: &str, digest: &str, other: &str, identity: &IssuanceIdentity)
    requires
        other@ != operation@, other@ != digest@, other@ != issuer@,
        *identity matches IssuanceIdentity::Prepared { provider_identity, request_digest }
            && provider_identity@ == issuer@ && request_digest@ == digest@,
{
    let recorded = RecordedMint { operation, generation: 7, identity, state: IssuanceState::Accepted, same_grant: true };
    let mint = Some((operation, digest));
    let sealed = Some(SealedMint { operation, digest, generation: 7 });
    let own = agrees_with_recorded(issuer, mint, sealed, recorded);
    let foreign = agrees_with_recorded(other, mint, sealed, recorded);
    let request = agrees_with_recorded(issuer, Some((operation, other)), sealed, recorded);
    let generation = agrees_with_recorded(issuer, mint, Some(SealedMint { operation, digest, generation: 8 }), recorded);
    let grant = agrees_with_recorded(issuer, mint, sealed, RecordedMint { same_grant: false, ..recorded });
    assert(own && !foreign && !request && !generation && !grant); // checks agrees_with_recorded_rule with check_agrees_with_recorded in retired_settlement::an_issuance_agrees_only_as_a_whole
}

fn check_supplied_removal() {
    let read = supplied_removal(false, None);
    let free = supplied_removal(false, Some(false));
    let waiting = supplied_removal(false, Some(true));
    let managed = supplied_removal(true, None);
    let managed_free = supplied_removal(true, Some(false));
    assert(read is ReadRevocations && free is Remove && waiting is Refuse && managed is Refuse && managed_free is Refuse); // checks supplied_removal_rule with check_supplied_removal in retired_settlement::a_waiting_revocation_keeps_supplied_credentials
}

fn check_supplied_row(name: &str, other: &str)
    requires other@ != name@,
{
    let row = SuppliedRow {
        schema: 1, ids: (name, name), sandboxes: (name, name), owners: (name, name), same_source: true, accepted: true,
    };
    let whole = supplied_row_matches(row);
    let schema = supplied_row_matches(SuppliedRow { schema: 2, ..row });
    let id = supplied_row_matches(SuppliedRow { ids: (name, other), ..row });
    let sandbox = supplied_row_matches(SuppliedRow { sandboxes: (name, other), ..row });
    assert(whole && !schema && !id && !sandbox);
    let owner = supplied_row_matches(SuppliedRow { owners: (name, other), ..row });
    let source = supplied_row_matches(SuppliedRow { same_source: false, ..row });
    let refused = supplied_row_matches(SuppliedRow { accepted: false, ..row });
    assert(!owner && !source && !refused); // checks supplied_row_rule with check_supplied_row in retired_settlement::only_a_whole_supplied_row_is_removed
}

fn check_debt_names(kind: CompensationDebtKind, shape: DebtPayloadShape, recorded: Option<bool>) {
    let revoke = CompensationDebtKind::CredentialRevoke;
    let request = DebtPayloadShape::Migrated { request: true, keys: 0, unobserved: false };
    let listed = debt_names(revoke, DebtPayloadShape::Listed, Some(true));
    let older = debt_names(revoke, request, None);
    let invalid = debt_names(revoke, DebtPayloadShape::Listed, Some(false));
    let other = debt_names(revoke, DebtPayloadShape::Other, Some(true));
    let foreign = debt_names(CompensationDebtKind::ChannelUnbind, DebtPayloadShape::Listed, Some(true));
    assert(listed is Named && older is Named && invalid is Nothing && other is Nothing && foreign is Refused); // checks debt_names_rule with check_debt_names in retired_settlement::a_debt_names_its_list_or_its_one_request
    let none = debt_names(revoke, DebtPayloadShape::Migrated { request: false, keys: 0, unobserved: false }, Some(true));
    let keys = debt_names(revoke, DebtPayloadShape::Migrated { request: true, keys: 1, unobserved: false }, Some(true));
    let unobserved = debt_names(revoke, DebtPayloadShape::Migrated { request: true, keys: 0, unobserved: true }, Some(true));
    assert(none is Nothing && keys is Nothing && unobserved is Nothing);
    let names = debt_names(kind, shape, recorded);
    assert((names is Refused) == !(kind is CredentialRevoke));
    assert(names is Named ==> recorded != Some(false));
}

fn check_retirement_target_equal() {
    let wanted = CredentialTarget::Key {
        provider_identity: "provider".to_string(), provider_key_id: "exact".to_string(),
    };
    let wrong_key = CredentialTarget::Key {
        provider_identity: "provider".to_string(), provider_key_id: "other".to_string(),
    };
    let wrong_provider = CredentialTarget::Key {
        provider_identity: "other".to_string(), provider_key_id: "exact".to_string(),
    };
    let mint = CredentialTarget::Mint {
        mint_op_id: "operation".to_string(), provider_identity: "provider".to_string(), request_digest: "digest".to_string(),
    };
    let wrong_operation = CredentialTarget::Mint {
        mint_op_id: "other".to_string(), provider_identity: "provider".to_string(), request_digest: "digest".to_string(),
    };
    let wrong_issuer = CredentialTarget::Mint {
        mint_op_id: "operation".to_string(), provider_identity: "other".to_string(), request_digest: "digest".to_string(),
    };
    let wrong_digest = CredentialTarget::Mint {
        mint_op_id: "operation".to_string(), provider_identity: "provider".to_string(), request_digest: "other".to_string(),
    };
    proof {
        reveal_strlit("provider");
        reveal_strlit("exact");
        reveal_strlit("other");
        reveal_strlit("operation");
        reveal_strlit("digest");
    }
    let key_ok = retirement_target_equal(&wanted, &wanted);
    let key_wrong = retirement_target_equal(&wanted, &wrong_key);
    let provider_wrong = retirement_target_equal(&wanted, &wrong_provider);
    let mint_ok = retirement_target_equal(&mint, &mint);
    let operation_wrong = retirement_target_equal(&mint, &wrong_operation);
    let issuer_wrong = retirement_target_equal(&mint, &wrong_issuer);
    let digest_wrong = retirement_target_equal(&mint, &wrong_digest);
    let different_kinds = retirement_target_equal(&mint, &wanted);
    assert(key_ok && !key_wrong && !provider_wrong && mint_ok && !operation_wrong && !issuer_wrong && !digest_wrong && !different_kinds); // checks retirement_target_equal_rule with check_retirement_target_equal in retired_settlement::all_sealed_target_coordinates_must_match
}

fn check_sealed_target_position() {
    let requested = CredentialTarget::Key {
        provider_identity: "provider".to_string(), provider_key_id: "exact".to_string(),
    };
    let absent = CredentialTarget::Key {
        provider_identity: "provider".to_string(), provider_key_id: "absent".to_string(),
    };
    let wrong = SealedCredentialTargetAuthority {
        target: CredentialTarget::Key {
            provider_identity: "provider".to_string(), provider_key_id: "wrong".to_string(),
        },
        issuance: None, connection_ref: None, original_grant: Some(10u64),
    };
    let first = SealedCredentialTargetAuthority {
        target: CredentialTarget::Key {
            provider_identity: "provider".to_string(), provider_key_id: "exact".to_string(),
        },
        issuance: None, connection_ref: None, original_grant: Some(20u64),
    };
    let later = SealedCredentialTargetAuthority {
        target: CredentialTarget::Key {
            provider_identity: "provider".to_string(), provider_key_id: "exact".to_string(),
        },
        issuance: None, connection_ref: None, original_grant: Some(30u64),
    };
    let entries: &[SealedCredentialTargetAuthority<u64>] = &[wrong, first, later];
    proof {
        reveal_strlit("provider");
        reveal_strlit("exact");
        reveal_strlit("wrong");
        reveal_strlit("absent");
        assert(entries@.len() == 3);
        assert(!retirement_target_matches(&entries@[0].target, &requested));
        assert(retirement_target_matches(&entries@[1].target, &requested));
        assert(retirement_target_matches(&entries@[2].target, &requested));
        assert forall|i: int| 0 <= i < 3 implies !retirement_target_matches(&(#[trigger] entries@[i]).target, &absent) by {
            assert(i == 0 || i == 1 || i == 2);
        }
    }
    let selected = sealed_target_position(entries, &requested);
    let missing = sealed_target_position(entries, &absent);
    assert(missing is None);
    assert(selected == Some(1usize)); // checks sealed_target_position_rule with check_sealed_target_position in retired_settlement::a_named_credential_keeps_its_own_sealed_authority
}

}
