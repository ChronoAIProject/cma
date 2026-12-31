use cma_conversation_service::file_write::{conditional_edit, route_literal, write_route};
use cma_conversation_service::file_write::{edit_digits, files_endpoint, same_fragment};

verus! {

pub fn check_route_literal(path: &[u8], token: &[u8], start: usize) {
    let actual = route_literal(path, token, start);
    let equal = route_literal(b"/files", b"", 6);
    let short = route_literal(b"files", b"files", 1);
    assert(equal && !short && (actual <==> same_fragment(path@, token@, start as int))); // checks route_literal_rule with check_route_literal in relay_write_precondition_boundaries
}

pub fn check_write_route(method: &[u8], path: &[u8]) {
    let actual = write_route(method, path);
    let ordinary = write_route(b"POST", path);
    let short = write_route(b"POST", b"/files");
    let read = write_route(b"GET", b"/api/v1/agents/a/files");
    assert(!short && !read && (ordinary <==> files_endpoint(path@)) && (actual <==> method@.len() == 4 && same_fragment(method@, b"POST"@, 0) && files_endpoint(path@))); // checks write_route_rule with check_write_route in relay_write_precondition_boundaries
}

pub fn check_conditional_edit(directory: bool, digest: Option<&[u8]>) {
    let actual = conditional_edit(directory, digest);
    let upper: &[u8] = &[b'F'; 64];
    proof {
        assert forall|i: int| 0 <= i < 64 implies #[trigger] upper@[i] == 70 by {}
        assert(edit_digits(upper@));
    }
    let exact = conditional_edit(false, Some(upper));
    let short = conditional_edit(false, None);
    let folder = conditional_edit(true, Some(upper));
    assert(exact && !short && !folder && (actual <==> !directory && digest is Some && edit_digits(digest->Some_0@))); // checks conditional_edit_rule with check_conditional_edit in relay_write_precondition_boundaries
}
}
