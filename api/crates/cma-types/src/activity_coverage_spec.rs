verus! {
// An authorized page adds the supplied retention information to the existing page.
pub open spec fn retained_page<T>(page: crate::Page<T>, retention: Option<ActivityRetention>, r: ActivityPage<T>) -> bool {
    r.items@ == page.items@ && r.next_cursor == page.next_cursor && r.retention == retention
}
}
