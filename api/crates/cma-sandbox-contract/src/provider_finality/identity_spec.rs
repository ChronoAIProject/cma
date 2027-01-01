verus! {

pub open spec fn provision_identity_rule(expected: ProvisionIdentity<'_>, observed: ProvisionIdentity<'_>) -> bool {
    &&& expected.scope@ == observed.scope@
    &&& expected.namespace@ == observed.namespace@
    &&& expected.name@ == observed.name@
    &&& expected.uid@ == observed.uid@
    &&& expected.generation == observed.generation
    &&& expected.binding_resource_version@ == observed.binding_resource_version@
    &&& expected.identity_sha256@ == observed.identity_sha256@
    &&& expected.operation_id@ == observed.operation_id@
    &&& expected.request_sha256@ == observed.request_sha256@
    &&& expected.provider_response_sha256@ == observed.provider_response_sha256@
    &&& expected.handle@ == observed.handle@
    &&& expected.pre_dispatch_list_version@ == observed.pre_dispatch_list_version@
}

}
