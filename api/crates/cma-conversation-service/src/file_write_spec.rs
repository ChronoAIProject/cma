verus! {

pub open spec fn file_write_marker_rule<T>(tag: T, result: (&str, T)) -> bool {
    result.0@ == "x-cma-file-write-not-entered"@ && result.1 == tag
}

pub open spec fn same_fragment(path: Seq<u8>, token: Seq<u8>, offset: int) -> bool {
    0 <= offset && offset + token.len() <= path.len()
        && forall|i: int| 0 <= i < token.len() ==> #[trigger] path[offset + i] == token[i]
}

pub open spec fn files_endpoint(path: Seq<u8>) -> bool {
    let prefix = b"/api/v1/agents/"@;
    let tail = b"/files"@;
    let cut = path.len() - tail.len();
    &&& prefix.len() <= cut
    &&& same_fragment(path, prefix, 0)
    &&& same_fragment(path, tail, cut)
    &&& forall|i: int| prefix.len() <= i < cut ==> #[trigger] path[i] != 47
}

pub open spec fn edit_digits(bytes: Seq<u8>) -> bool {
    bytes.len() == 64 && forall|i: int| 0 <= i < 64 ==> {
        let byte = #[trigger] bytes[i];
        48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
    }
}

pub open spec fn route_literal_rule(path: &[u8], token: &[u8], start: usize, result: bool) -> bool {
    result <==> same_fragment(path@, token@, start as int)
}

pub open spec fn write_route_rule(method: &[u8], path: &[u8], result: bool) -> bool {
    result <==> method@.len() == 4 && same_fragment(method@, b"POST"@, 0) && files_endpoint(path@)
}

pub open spec fn conditional_edit_rule(directory: bool, digest: Option<&[u8]>, result: bool) -> bool {
    result <==> !directory && digest is Some && edit_digits(digest->Some_0@)
}
}
