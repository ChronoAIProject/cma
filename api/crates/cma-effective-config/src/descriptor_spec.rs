use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn descriptor_fields_rule(descriptor: &Descriptor, fields: DescriptorFields) -> bool {
    let (name, deps, labels, phase, reason) = descriptor_input(descriptor);
    &&& fields.name == name
    &&& fields.kind == protection_input(descriptor).0
    &&& fields.phase == phase
    &&& fields.scope == descriptor_scope(descriptor)
    &&& fields.dependencies@ == deps
    &&& fields.labels@ == labels
    &&& fields.effect == descriptor_effect(descriptor)
    &&& fields.deferred_reason == reason
}

pub closed spec fn descriptor_scope(descriptor: &Descriptor) -> Scope {
    descriptor.scope
}

pub closed spec fn descriptor_effect(descriptor: &Descriptor) -> bool {
    descriptor.effect
}

pub open spec fn descriptor_protection(descriptor: &Descriptor, protected: bool) -> bool {
    let (kind, name) = protection_input(descriptor);
    crate::checked_observation::descriptor_protection_rule(kind, name, protected)
}

pub closed spec fn protection_input(descriptor: &Descriptor) -> (Kind, Seq<u8>) {
    (descriptor.kind, descriptor.name.spec_bytes())
}

pub closed spec fn descriptor_input(descriptor: &Descriptor) -> (
    &'static str, Seq<&'static str>, Seq<&'static str>, ReadPhase, Option<crate::Reason>,
) {
    (descriptor.name, descriptor.dependencies@, descriptor.labels@, descriptor.phase, descriptor.deferred_reason)
}

pub open spec fn valid_descriptor_instance(descriptor: &Descriptor, accepted: bool) -> bool {
    let (name, dependencies, labels, phase, reason) = descriptor_input(descriptor);
    crate::checked_descriptor_validity::descriptor_rule(
        name, dependencies, labels, phase is Deferred, reason is Some, accepted,
    )
}

}
