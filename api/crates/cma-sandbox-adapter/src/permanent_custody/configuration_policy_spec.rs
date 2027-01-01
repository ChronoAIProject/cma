verus! {

pub open spec fn custody_absolute_path_rule(path: Seq<&[u8]>, absolute: bool) -> bool {
    absolute <==> path.len() > 0 && path[0]@ == seq![b'/']
}

pub open spec fn custody_same_path_rule(left: Seq<&[u8]>, right: Seq<&[u8]>, same: bool) -> bool {
    same <==> (
        left.len() == right.len() && forall |i: int| 0 <= i < left.len()
            ==> (#[trigger] left[i])@ == right[i]@
    )
}

pub open spec fn custody_config_paths_rule(
    write_path: Option<&[&[u8]]>, verify_path: &[&[u8]], allowed: bool,
) -> bool {
    allowed <==> (
        custody_absolute_path_rule(verify_path@, true)
        && match write_path {
            None => true,
            Some(writer) => custody_absolute_path_rule(writer@, true)
                && custody_same_path_rule(writer@, verify_path@, false),
        }
    )
}

}
