use cma_sandbox_adapter::archive_source::directory_policy::{
    archive_directory_child, archive_directory_end, archive_existing_path,
};
use vstd::prelude::*;

verus! {

pub fn check_archive_directory_end(errno: Option<i32>) {
    let complete = archive_directory_end(errno);
    let ghost exact = match errno {
        Some(value) => complete == (value >= 0 && value <= 0),
        None => !complete,
    };
    assert(exact); // checks archive_directory_end_rule with check_archive_directory_end in archive_directory_completion_requires_zero_errno
    let zero = archive_directory_end(Some(0));
    let failure = archive_directory_end(Some(1));
    let absent = archive_directory_end(None);
    assert(zero && !failure && !absent);
}

pub fn check_archive_directory_child(
    name: &[u8],
    current: &[u8],
    parent: &[u8],
    nearby: &[u8],
)
    requires
        current@ == seq![46u8],
        parent@ == seq![46u8, 46u8],
        nearby@ == seq![46u8, 46u8, 46u8],
{
    let child = archive_directory_child(name);
    let ghost reserved = name.len() == 1 && name@[0] == 46
        || name.len() == 2 && name@[0] == 46 && name@[1] == 46;
    assert(!child == reserved) by { // checks archive_directory_child_rule with check_archive_directory_child in archive_directory_selects_and_orders_native_children
        if name.len() == 1 && name@[0] == 46 {
            assert(name@ =~= seq![b'.']);
        }
        if name.len() == 2 && name@[0] == 46 && name@[1] == 46 {
            assert(name@ =~= seq![b'.', b'.']);
        }
    };
    assert(current@ == seq![b'.']);
    assert(parent@ == seq![b'.', b'.']);
    assert(nearby@.len() == 3);
    assert(seq![b'.'].len() == 1 && seq![b'.', b'.'].len() == 2);
    assert(nearby@ != seq![b'.'] && nearby@ != seq![b'.', b'.']);
    let current = archive_directory_child(current);
    let parent = archive_directory_child(parent);
    let nearby = archive_directory_child(nearby);
    assert(!current && !parent && nearby);
}

pub fn check_archive_existing_path(errno: Option<i32>) {
    let found = archive_existing_path(errno);
    let ghost exact = match errno {
        Some(code) => 16 < code && code < 18,
        None => false,
    };
    assert(found == exact); // checks archive_existing_path_rule with check_archive_existing_path in archive_native_errno_distinguishes_adjacent_results
    let collision = archive_existing_path(Some(17));
    let lower = archive_existing_path(Some(16));
    let higher = archive_existing_path(Some(18));
    let absent = archive_existing_path(None);
    assert(collision && !lower && !higher && !absent);
}

}
