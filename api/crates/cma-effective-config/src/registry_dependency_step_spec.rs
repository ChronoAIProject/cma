::vstd::prelude::proof! {
    let current = dependency_bytes(dependencies@, index as int);
    let name = dependencies@[index as int];
    assert(dependency_bytes(dependencies@, index as int + 1)
        == current + name.spec_bytes().len() + 3);
}
