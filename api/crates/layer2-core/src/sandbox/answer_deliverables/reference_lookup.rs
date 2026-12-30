//! Select the earliest reference matching the requested deliverable ID.

pub fn first_matching_reference(length: usize, matches: impl Fn(usize) -> bool) -> Option<usize> {
    for index in 0..length {
        if matches(index) {
            return Some(index);
        }
    }
    None
}
