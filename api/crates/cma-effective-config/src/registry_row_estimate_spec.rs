::vstd::prelude::proof! {
    let (name, dependencies, _, _, _) = crate::descriptor::descriptor_input(descriptor);
    let actual_kind = crate::descriptor::protection_input(descriptor).0;
    let exact_dependencies = dependency_bytes(dependencies, dependencies.len() as int);
    let exact = 210 + 2 * name.spec_bytes().len() + tag.spec_bytes().len()
        + value + exact_dependencies;
    assert(kind_name_rule(actual_kind, tag));
    assert(value_size_rule(descriptor_protection(descriptor, true), estimate_kind(actual_kind), value));
    assert(measured(dependency_size, exact_dependencies));
    if dependency_size is Some {
        assert(dependency_size->Some_0 as int == exact_dependencies);
    } else {
        assert(exact_dependencies > usize::MAX);
    }
    assert(measured(bound, exact));
    assert(estimated_row(descriptor, bound));
}
