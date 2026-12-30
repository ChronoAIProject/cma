verus! {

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
