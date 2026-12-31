use cma_api_rest::admin_permission_rules::*;
use cma_api_rest::admin_money_failure_rules::AdminCoreFailure;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_collection_core(reason: AdminCoreFailure<u8>) {
    let result = collection_core(reason);
    assert(reason is Forbidden ==> result == CollectionFailure::NotAnOperator); // checks collection_core_rule with admin_permission_client::check_collection_core in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let paused = collection_core(AdminCoreFailure::<u8>::AdmissionPaused);
    let invalid = collection_core(AdminCoreFailure::<u8>::InvalidPressurePolicy);
    assert(paused == CollectionFailure::AdmissionPaused && invalid == CollectionFailure::InvalidRequest);
}

pub fn check_collection_operator(reason: OperatorFailure) {
    let result = collection_operator(reason);
    assert(reason is Forbidden ==> result == CollectionFailure::NotAnOperator); // checks collection_operator_rule with admin_permission_client::check_collection_operator in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let missing = collection_operator(OperatorFailure::NotFound);
    let protected = collection_operator(OperatorFailure::ProtectedProfile);
    assert(missing == CollectionFailure::NotFound && protected == CollectionFailure::Conflict);
}

pub fn check_collection_response(reason: CollectionFailure) {
    let result = collection_response(reason);
    assert(reason is NotAnOperator ==> result == CollectionReply::NotAnOperator); // checks collection_response_rule with admin_permission_client::check_collection_response in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let reused = collection_response(CollectionFailure::IdempotencyKeyReused);
    let gone = collection_response(CollectionFailure::Gone);
    assert(reused == CollectionReply::Problem((422,"idempotency-key-reused","This Idempotency-Key was already used with a different request.","idempotency_key_reused")));
    assert(gone == CollectionReply::Problem((410,"warm-pool-gone","This warm pool was retired and accepts no further changes.","warm_pool_gone")));
}

pub fn check_protected_operator(reason: OperatorFailure,kind: ProtectedResourceKind) {
    let result = protected_operator(reason,kind);
    assert(reason is Forbidden || reason is NotFound ==> result == ProtectedFailure::Hidden(kind)); // checks protected_operator_rule with admin_permission_client::check_protected_operator in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let a = protected_operator(OperatorFailure::Forbidden,ProtectedResourceKind::Sandbox);
    let b = protected_operator(OperatorFailure::NotFound,ProtectedResourceKind::Profile);
    assert(a == ProtectedFailure::Hidden(ProtectedResourceKind::Sandbox) && b == ProtectedFailure::Hidden(ProtectedResourceKind::Profile));
}

pub fn check_protected_response(reason: ProtectedFailure) {
    let result = protected_response(reason);
    assert(reason == ProtectedFailure::Hidden(ProtectedResourceKind::Sandbox) ==> result == (404,"sandbox-not-found","No sandbox matches this request.","sandbox_not_found")); // checks protected_response_rule with admin_permission_client::check_protected_response in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let profile = protected_response(ProtectedFailure::Hidden(ProtectedResourceKind::Profile));
    let protected = protected_response(ProtectedFailure::ProtectedProfile);
    assert(profile == (404,"profile-not-found","No profile matches this request.","profile_not_found"));
    assert(protected == (409,"profile-protected","Deployment-owned profiles cannot be retired.","profile_protected"));
}

pub fn check_pool_failure(reason: WarmPoolFailure) {
    let result = warm_pool_failure(reason);
    assert(reason is Forbidden ==> result == CollectionFailure::NotAnOperator); // checks warm_pool_failure_rule with admin_permission_client::check_pool_failure in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let ambiguous = warm_pool_failure(WarmPoolFailure::Ambiguous);
    let drift = warm_pool_failure(WarmPoolFailure::ProviderConfigurationDrift);
    assert(ambiguous == CollectionFailure::WarmPoolAmbiguous && drift == CollectionFailure::Unavailable);
}

pub fn check_pool_write(reason: WarmPoolWriteFailure) {
    let result = warm_pool_write(reason);
    assert(reason is Gone ==> result == CollectionFailure::Gone); // checks warm_pool_write_rule with admin_permission_client::check_pool_write in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let reused = warm_pool_write(WarmPoolWriteFailure::IdempotencyKeyReused);
    let hidden = warm_pool_write(WarmPoolWriteFailure::Pool(WarmPoolFailure::Forbidden));
    assert(reused == CollectionFailure::IdempotencyKeyReused && hidden == CollectionFailure::NotAnOperator);
}

pub fn check_switch_route(path: &[u8], settings: &[u8], projection: &[u8]) {
    let result = switch_route_path(path,settings,projection);
    assert(path@ == projection@ ==> result); // checks switch_route_path_rule with admin_permission_client::check_switch_route in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let accepted = switch_route_path(projection,settings,projection);
    let p: &[u8] = &[b'x', b'y'];
    let prefix: &[u8] = &[b'x'];
    let empty: &[u8] = &[];
    proof {
        assert(p@ =~= seq![b'x', b'y']);
        assert(prefix@ =~= seq![b'x']);
        assert(empty@ =~= Seq::<u8>::empty());
    }
    let denied = switch_route_path(p,prefix,empty);
    assert(accepted);
    assert(!denied);
}

pub fn check_migration_problem(reason: MigrationFailure) {
    let result = migration_problem(reason);
    assert(reason is Forbidden ==> result == MigrationReply::Forbidden); // checks migration_problem_rule with admin_permission_client::check_migration_problem in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let not_admitted = migration_problem(MigrationFailure::NotAdmitted);
    let absent = migration_problem(MigrationFailure::NotFound);
    assert(not_admitted == MigrationReply::Conflict("runtime_migration_not_admitted") && absent == MigrationReply::SandboxNotFound);
}

pub fn check_switch_failure(reason: SwitchFailure<u8>) {
    let result = switch_failure(reason);
    assert(reason is Forbidden ==> result.0 == 403); // checks switch_failure_rule with admin_permission_client::check_switch_failure in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let known = switch_failure(SwitchFailure::Missing(13u8));
    let unknown = switch_failure(SwitchFailure::Unknown(19u8));
    assert(known == (404,"runtime_switch_receipt_unconfirmed",Some("No confirmed receipt is visible for this operation."),Some(13)));
    assert(unknown == (503,"runtime_switch_outcome_unknown",None,Some(19)));
}

pub fn check_binding_observation(observed: Result<Result<u16,BindingFailure>,u8>) {
    let result = binding_observation(observed);
    assert(observed is Ok && observed->Ok_0 == Err(BindingFailure::Forbidden) ==> result == BindingObservation::Forbidden); // checks binding_observation_rule with admin_permission_client::check_binding_observation in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let accepted = binding_observation(Ok::<_,u8>(Ok::<u16,BindingFailure>(21)));
    let expired = binding_observation(Err::<Result<u16,BindingFailure>,u8>(23));
    assert(accepted == BindingObservation::Completed(21) && expired == BindingObservation::Unavailable);
}

pub fn check_binding_size(length: usize) {
    let result = binding_size_allowed(length);
    assert(result <==> length <= 524288); // checks binding_size_rule with admin_permission_client::check_binding_size in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let accepted = binding_size_allowed(524288);
    let refused = binding_size_allowed(524289);
    assert(accepted && !refused);
}

pub fn check_binding_name(name: &str) {
    let result = binding_name_allowed(name);
    assert(result ==> name.spec_bytes().len() <= 200); // checks binding_name_rule with admin_permission_client::check_binding_name in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    proof {
        reveal_strlit("x");
        reveal_strlit("\u{007f}");
        assert("x"@ =~= seq!['x']);
        is_ascii_spec_bytes("x");
        assert("x".spec_bytes() =~= seq![b'x']);
        assert forall|i: int| 0 <= i < "x"@.len() implies !binding_control(#[trigger] "x"@[i]) by {
            assert("x"@[0] == 'x');
        };
        assert("\u{007f}"@ =~= seq!['\u{007f}']);
        assert(binding_control("\u{007f}"@[0]));
    }
    let accepted = binding_name_allowed("x");
    let refused = binding_name_allowed("\u{007f}");
    assert(accepted && !refused);
}

pub fn check_operator_observation(service: Option<u16>) {
    let result = operator_observation_source(service);
    assert(service.is_some() ==> result == OperatorObservationSource::Available(service.unwrap())); // checks operator_observation_source_rule with admin_permission_client::check_operator_observation in admin_permission_failures_keep_hidden_resources_and_route_boundaries
    let available = operator_observation_source(Some(33u16));
    let unavailable = operator_observation_source::<u16>(None);
    assert(available == OperatorObservationSource::Available(33) && unavailable == OperatorObservationSource::Unavailable);
}

}
