verus! {

pub open spec fn binding_digest_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn runtime_environment_rule(
    retained: &RuntimeBinding,
    current: &RuntimeBinding,
    matches: bool,
) -> bool {
    matches <==> (
        retained.runtime_id@,
        retained.runtime_version@,
        retained.provision_generation,
    ) == (
        current.runtime_id@,
        current.runtime_version@,
        current.provision_generation,
    )
}

pub open spec fn exact_runtime_binding_fields(value: &RuntimeBinding)
    -> (Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>)
{
    let boot = match &value.boot_id {
        Some(boot) => Some(boot@),
        None => None,
    };
    (boot, value.runtime_id@, value.runtime_version@, value.provision_generation, value.bound_at@)
}

pub open spec fn exact_runtime_binding_rule(left: &RuntimeBinding, right: &RuntimeBinding, equal: bool) -> bool {
    equal == (exact_runtime_binding_fields(left) == exact_runtime_binding_fields(right))
}

pub open spec fn runtime_generation_successor_rule(
    current: Option<&RuntimeBinding>,
    next: Option<&RuntimeBinding>,
    stored_high_water: u64,
    next_high_water: u64,
    allowed: bool,
) -> bool {
    let same_handle = current is Some && next is Some
        && current->0.runtime_id@ == next->0.runtime_id@;
    let retained_boot = same_handle && current->0.boot_id is Some;
    let retained_generation = same_handle && current->0.provision_generation is Some;
    let new_handle = next is Some && !same_handle;
    allowed <==> (stored_high_water <= next_high_water
        && (retained_boot ==> next->0.boot_id is Some
            && current->0.boot_id->0@ == next->0.boot_id->0@)
        && (retained_generation ==> current->0.provision_generation == next->0.provision_generation)
        && (new_handle ==> match next->0.provision_generation {
            Some(generation) => generation >= stored_high_water,
            None => stored_high_water == 0,
        }))
}

pub open spec fn runtime_boot_id_shape_rule(binding: &RuntimeBinding, valid: bool) -> bool {
    valid == match &binding.boot_id {
        None => true,
        Some(boot) => {
            let bytes = vstd::utf8::encode_utf8(boot@);
            binding.provision_generation is Some && bytes.len() == 32
                && forall|index: int| 0 <= index < bytes.len() ==> binding_digest_byte(#[trigger] bytes[index])
        },
    }
}

} // verus!
