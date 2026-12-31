verus! {

pub open spec fn quantity_field_rule(field: Option<&str>, result: bool) -> bool {
    result <==> match field {
        None => false,
        Some(name) => name@ == "cpu"@ || name@ == "memory"@ || name@ == "storage"@,
    }
}

pub open spec fn omitted_false_rule(field: &str, result: bool) -> bool {
    result <==> (field@ == "hostNetwork"@ || field@ == "hostPID"@ || field@ == "hostIPC"@
        || field@ == "shareProcessNamespace"@ || field@ == "privileged"@ || field@ == "readOnly"@)
}

pub open spec fn quantity_tolerance_rule(difference: u64, tolerance: u64, result: bool) -> bool {
    let ordered = 0x7ff0_0000_0000_0000u64;
    result <==> (difference <= ordered && tolerance <= ordered && difference <= tolerance)
}

pub open spec fn quantity_digit(byte: u8) -> bool {
    (b'0' <= byte <= b'9') || byte == b'-' || byte == b'+' || byte == b'.'
}

pub open spec fn quantity_prefix_rule(value: Seq<u8>, result: usize) -> bool {
    &&& result <= value.len()
    &&& forall|i: int| 0 <= i < result ==> quantity_digit(#[trigger] value[i])
    &&& result < value.len() ==> !quantity_digit(value[result as int])
}

pub open spec fn quantity_scale_rule(suffix: &str, result: Option<(u64, u64)>) -> bool {
    result == if suffix@ == ""@ { Some((1u64, 1u64)) }
    else if suffix@ == "n"@ { Some((1u64, 1_000_000_000u64)) }
    else if suffix@ == "u"@ { Some((1u64, 1_000_000u64)) }
    else if suffix@ == "m"@ { Some((1u64, 1_000u64)) }
    else if suffix@ == "k"@ { Some((1_000u64, 1u64)) }
    else if suffix@ == "M"@ { Some((1_000_000u64, 1u64)) }
    else if suffix@ == "G"@ { Some((1_000_000_000u64, 1u64)) }
    else if suffix@ == "T"@ { Some((1_000_000_000_000u64, 1u64)) }
    else if suffix@ == "P"@ { Some((1_000_000_000_000_000u64, 1u64)) }
    else if suffix@ == "E"@ { Some((1_000_000_000_000_000_000u64, 1u64)) }
    else if suffix@ == "Ki"@ { Some((1024u64, 1u64)) }
    else if suffix@ == "Mi"@ { Some((1_048_576u64, 1u64)) }
    else if suffix@ == "Gi"@ { Some((1_073_741_824u64, 1u64)) }
    else if suffix@ == "Ti"@ { Some((1_099_511_627_776u64, 1u64)) }
    else if suffix@ == "Pi"@ { Some((1_125_899_906_842_624u64, 1u64)) }
    else if suffix@ == "Ei"@ { Some((1_152_921_504_606_846_976u64, 1u64)) }
    else { None }
}

}
