use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn collection_core_rule<D>(reason: AdminCoreFailure<D>, result: CollectionFailure) -> bool {
    use CollectionFailure::*;
    &&& (result == AdmissionPaused <==> reason is AdmissionPaused)
    &&& (result == AdmissionWritesUnavailable <==> reason is AdmissionControlWritesUnavailable)
    &&& (result == NotAnOperator <==> reason is Forbidden)
    &&& (result == InvalidRequest <==> reason is InvalidRequest || reason is InvalidPressurePolicy || reason is ServiceNotGranted)
    &&& (result == Conflict <==> reason is InvalidState)
    &&& (result == Unavailable <==> !(reason is AdmissionPaused || reason is AdmissionControlWritesUnavailable || reason is Forbidden || reason is InvalidRequest || reason is InvalidPressurePolicy || reason is ServiceNotGranted || reason is InvalidState))
}

pub open spec fn collection_operator_rule(reason: OperatorFailure,result: CollectionFailure) -> bool {
    use CollectionFailure::*;
    &&& (result == NotAnOperator <==> reason is Forbidden)
    &&& (result == NotFound <==> reason is NotFound)
    &&& (result == InvalidRequest <==> reason is InvalidRequest)
    &&& (result == Conflict <==> reason is InvalidState || reason is ProtectedProfile)
    &&& (result == Unavailable <==> reason is Unavailable)
}

pub open spec fn collection_status(reason: CollectionFailure) -> u16 {
    use CollectionFailure::*;
    match reason {
        InvalidRequest => 400,
        WarmPoolAmbiguous | Conflict => 409,
        NotFound => 404,
        Unavailable => 503,
        IdempotencyKeyReused => 422,
        Gone => 410,
        _ => 0,
    }
}

pub open spec fn collection_text(reason: CollectionFailure) -> (&'static str,&'static str,&'static str) {
    use CollectionFailure::*;
    match reason {
        InvalidRequest => ("invalid-admin-request","The operator request parameters are not valid.","invalid_admin_request"),
        WarmPoolAmbiguous => ("warm-pool-ambiguous","Disable the conflicting legacy pool before selecting a default.","warm_pool_ambiguous"),
        Conflict => ("operator-conflict","The operator action conflicts with current resource state.","operator_conflict"),
        NotFound => ("operator-resource-not-found","No operator resource matches this request.","operator_resource_not_found"),
        Unavailable => ("operator-service-unavailable","An operator dependency could not complete this request.","operator_service_unavailable"),
        IdempotencyKeyReused => ("idempotency-key-reused","This Idempotency-Key was already used with a different request.","idempotency_key_reused"),
        Gone => ("warm-pool-gone","This warm pool was retired and accepts no further changes.","warm_pool_gone"),
        _ => ("","",""),
    }
}

pub open spec fn collection_response_rule(reason: CollectionFailure, result: CollectionReply) -> bool {
    &&& (result == CollectionReply::NotAnOperator <==> reason is NotAnOperator)
    &&& (result == CollectionReply::AdmissionPaused <==> reason is AdmissionPaused)
    &&& (result == CollectionReply::AdmissionWritesUnavailable <==> reason is AdmissionWritesUnavailable)
    &&& (result is Problem <==> !(reason is NotAnOperator || reason is AdmissionPaused || reason is AdmissionWritesUnavailable))
    &&& (match result {
        CollectionReply::Problem(metadata) => metadata.0 == collection_status(reason) && (metadata.1,metadata.2,metadata.3) == collection_text(reason),
        _ => true,
    })
}

pub open spec fn protected_operator_rule(reason: OperatorFailure,kind: ProtectedResourceKind,result: ProtectedFailure) -> bool {
    &&& (result == ProtectedFailure::Hidden(kind) <==> reason is Forbidden || reason is NotFound)
    &&& (result == ProtectedFailure::InvalidRequest <==> reason is InvalidRequest)
    &&& (result == ProtectedFailure::Conflict <==> reason is InvalidState)
    &&& (result == ProtectedFailure::ProtectedProfile <==> reason is ProtectedProfile)
    &&& (result == ProtectedFailure::Unavailable <==> reason is Unavailable)
}

pub open spec fn protected_response_rule(reason: ProtectedFailure,result: MoneyProblem) -> bool {
    &&& (reason == ProtectedFailure::Hidden(ProtectedResourceKind::Sandbox) ==> result == (404,"sandbox-not-found","No sandbox matches this request.","sandbox_not_found"))
    &&& (reason == ProtectedFailure::Hidden(ProtectedResourceKind::Profile) ==> result == (404,"profile-not-found","No profile matches this request.","profile_not_found"))
    &&& (reason is InvalidRequest ==> result == (400,"invalid-admin-request","The operator request parameters are not valid.","invalid_admin_request"))
    &&& (reason is Conflict ==> result == (409,"operator-conflict","The operator action conflicts with current resource state.","operator_conflict"))
    &&& (reason is ProtectedProfile ==> result == (409,"profile-protected","Deployment-owned profiles cannot be retired.","profile_protected"))
    &&& (reason is Unavailable ==> result == (503,"operator-service-unavailable","An operator dependency could not complete this request.","operator_service_unavailable"))
}

pub open spec fn warm_pool_failure_rule(reason: WarmPoolFailure,result: CollectionFailure) -> bool {
    use CollectionFailure::*;
    &&& (result == NotAnOperator <==> reason is Forbidden)
    &&& (result == InvalidRequest <==> reason is Invalid)
    &&& (result == Conflict <==> reason is Conflict)
    &&& (result == WarmPoolAmbiguous <==> reason is Ambiguous)
    &&& (result == NotFound <==> reason is NotFound)
    &&& (result == Unavailable <==> reason is Unavailable || reason is ProviderConfigurationDrift)
}

pub open spec fn warm_pool_write_rule(reason: WarmPoolWriteFailure,result: CollectionFailure) -> bool {
    &&& (reason is IdempotencyKeyReused ==> result == CollectionFailure::IdempotencyKeyReused)
    &&& (reason is Gone ==> result == CollectionFailure::Gone)
    &&& (match reason { WarmPoolWriteFailure::Pool(error) => warm_pool_failure_rule(error,result), _ => true })
}

pub open spec fn switch_route_path_rule(path: Seq<u8>,settings: Seq<u8>,projection: Seq<u8>,result: bool) -> bool {
    result <==> path == projection
        || (path.len() >= settings.len()
            && path.subrange(0, settings.len() as int) == settings
            && (path.len() == settings.len() || path[settings.len() as int] == b'/'))
}

pub open spec fn migration_problem_rule(reason: MigrationFailure,result: MigrationReply) -> bool {
    &&& (reason is Forbidden <==> result == MigrationReply::Forbidden)
    &&& (reason is NotFound <==> result == MigrationReply::SandboxNotFound)
    &&& (reason is NotAdmitted <==> result == MigrationReply::Conflict("runtime_migration_not_admitted"))
    &&& (reason is Unavailable <==> result == MigrationReply::Unavailable)
}

pub open spec fn switch_status<I>(reason: SwitchFailure<I>) -> u16 {
    use SwitchFailure::*;
    match reason {
        Unauthenticated=>401, Oversize=>413, Missing(_)=>404, Forbidden=>403, InvalidChange=>422,
        VersionConflict|OperationConflict=>409, _=>503,
    }
}

pub open spec fn switch_code<I>(reason: SwitchFailure<I>) -> &'static str {
    use SwitchFailure::*;
    match reason {
        Unauthenticated=>"runtime_switch_auth_required", Oversize=>"runtime_switch_request_too_large",
        Missing(_)=>"runtime_switch_receipt_unconfirmed", Forbidden=>"runtime_switch_forbidden",
        InvalidChange=>"runtime_switch_invalid_change", WritesDisabled=>"runtime_switch_writes_disabled",
        Uninitialized=>"runtime_switch_uninitialized", Malformed=>"runtime_switch_incompatible",
        Unavailable=>"runtime_switch_unavailable", VersionConflict=>"runtime_switch_version_conflict",
        OperationConflict=>"runtime_switch_operation_conflict", Unknown(_)=>"runtime_switch_outcome_unknown",
    }
}

pub open spec fn switch_failure_rule<I>(reason: SwitchFailure<I>,result: (u16,&'static str,Option<&'static str>,Option<I>)) -> bool {
    &&& result.0 == switch_status(reason)
    &&& result.1 == switch_code(reason)
    &&& (reason is Unauthenticated ==> result.2 == Some("Gateway service authentication is required."))
    &&& (reason is Oversize ==> result.2 == Some("The request exceeds 4096 bytes."))
    &&& (reason is Missing ==> result.2 == Some("No confirmed receipt is visible for this operation."))
    &&& (!(reason is Unauthenticated || reason is Oversize || reason is Missing) ==> result.2.is_none())
    &&& (match reason { SwitchFailure::Missing(id)|SwitchFailure::Unknown(id) => result.3 == Some(id), _=>result.3.is_none() })
}

pub open spec fn binding_observation_rule<T,D>(observed: Result<Result<T,BindingFailure>,D>,result: BindingObservation<T>) -> bool {
    &&& (result is Completed <==> observed is Ok && observed->Ok_0 is Ok)
    &&& (observed is Ok && observed->Ok_0 is Ok ==> result == BindingObservation::Completed((observed->Ok_0)->Ok_0))
    &&& (result == BindingObservation::Forbidden <==> observed is Ok && observed->Ok_0 == Err(BindingFailure::Forbidden))
    &&& (result == BindingObservation::Unavailable <==> observed is Err || observed is Ok && observed->Ok_0 == Err(BindingFailure::Unavailable))
}

pub open spec fn binding_size_rule(length: usize,result: bool) -> bool {
    result <==> length <= 524288
}

pub open spec fn binding_control(c: char) -> bool {
    (c as u32) < 32 || (127 <= (c as u32) <= 159)
}

pub open spec fn inspected_binding_name(name: Seq<char>,remaining: Seq<char>) -> bool {
    let consumed = name.len() - remaining.len();
    &&& 0 <= consumed
    &&& remaining =~= name.skip(consumed)
    &&& forall|i: int| 0 <= i < consumed ==> !binding_control(#[trigger] name[i])
}

pub open spec fn binding_name_rule(name: &str,result: bool) -> bool {
    result <==> name.spec_bytes().len() <= 200 && forall|i:int| 0 <= i < name@.len() ==> !binding_control(#[trigger] name@[i])
}

pub open spec fn operator_observation_source_rule<S>(service: Option<S>, result: OperatorObservationSource<S>) -> bool {
    &&& (service.is_none() ==> result == OperatorObservationSource::Unavailable)
    &&& (service.is_some() ==> result == OperatorObservationSource::Available(service.unwrap()))
}

}
