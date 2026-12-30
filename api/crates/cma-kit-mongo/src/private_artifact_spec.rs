verus! {

pub open spec fn path_admitted_rule(absolute: bool, file_name: bool, result: bool) -> bool {
    result == (absolute && file_name)
}

pub open spec fn parent_admitted_rule(directory: bool, mode: u32, result: bool) -> bool {
    result == (directory && mode & 0o777 == 0o700)
}

pub open spec fn input_admitted_rule(regular: bool, mode: u32, links: u64, size: u64, maximum: u64, result: bool) -> bool {
    result == (regular && mode & 0o777 == 0o600 && links == 1 && size <= maximum)
}

pub open spec fn same_file_rule(before: (u64, u64), opened: (u64, u64), result: bool) -> bool {
    result == (before.0 == opened.0 && before.1 == opened.1)
}

pub open spec fn read_ceiling_rule(maximum: u64, result: u64) -> bool {
    result as int == if maximum == u64::MAX { u64::MAX as int } else { maximum as int + 1 }
}

pub open spec fn read_size_admitted_rule(size: u64, maximum: u64, result: bool) -> bool {
    result == (size <= maximum)
}

pub open spec fn private_create_options_rule(options: (bool, bool, u32)) -> bool {
    &&& options.0
    &&& options.1
    &&& options.2 == 0o600
}

} // verus!
