verus! {

pub open spec fn instruction_path_rule(observed: &str, expected: &str, result: bool) -> bool {
    result <==> observed@ == expected@
}

pub open spec fn file_read_bound_rule(size: u64, encoded: usize, result: bool) -> bool {
    result <==> size <= 32_768 && encoded <= 43_692
}

pub open spec fn same_instructions_rule(actual: &[u8], expected: &[u8], result: bool) -> bool {
    result <==> actual@ =~= expected@
}

pub open spec fn goal_input_capacity_rule(home: usize, session: usize, result: Option<(usize, usize)>) -> bool {
    match result {
        Some((full, bytes)) => full as int == home as int + 6
            && bytes as int == (home as int + 6 + session as int) * 6 + 24,
        None => (home as int + 6 + session as int) * 6 + 24 > usize::MAX,
    }
}

pub open spec fn instruction_capacity_rule(bytes: usize, result: Option<usize>) -> bool {
    match result {
        Some(capacity) => capacity as int == bytes as int + 10,
        None => bytes as int + 10 > usize::MAX,
    }
}

}
