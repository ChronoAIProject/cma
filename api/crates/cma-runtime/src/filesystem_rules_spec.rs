use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn observed_relative_path_rule(
    original: &str, converted: Option<&str>, components: &[PathPart<'_>], allowed: bool,
) -> bool {
    let exact = converted is Some && converted->Some_0@ == original@;
    let bytes = original.spec_bytes();
    let envelope = 1 <= bytes.len() <= 1024
        && (forall|i: int| 0 <= i < bytes.len() ==> !(#[trigger] bytes[i] == 0 || bytes[i] == 92));
    let normal = forall|i: int| 0 <= i < components@.len() ==> (#[trigger] components@[i]) is Normal;
    &&& (allowed ==> exact && envelope)
    &&& (allowed ==> normal)
    &&& (exact && envelope && normal ==> allowed)
}

}
