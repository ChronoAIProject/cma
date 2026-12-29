use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn file_control_scalar(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn file_control_free_rule(text: Seq<char>) -> bool {
    forall |i: int| 0 <= i < text.len() ==> !file_control_scalar(#[trigger] text[i])
}

pub open spec fn file_control_free_prefix(text: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed
    &&& rest =~= text.skip(consumed)
    &&& (forall |i: int| 0 <= i < consumed ==> !file_control_scalar(#[trigger] text[i]))
}

pub open spec fn file_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn file_identity_rule(sandbox: Seq<char>, generation: u64, boot: Seq<u8>) -> bool {
    &&& 1 <= encode_utf8(sandbox).len() <= 256
    &&& file_control_free_rule(sandbox)
    &&& generation > 0
    &&& boot.len() == 32
    &&& (forall |i: int| 0 <= i < boot.len() ==> file_hex_byte(#[trigger] boot[i]))
}

pub open spec fn file_path_bytes_allowed(bytes: Seq<u8>) -> bool {
    &&& bytes.len() <= 1024
    &&& (forall |i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i];
        byte != 0 && byte != b'\\'
    })
}

#[verifier::prophetic]
pub open spec fn file_path_probe_ready<P: FnOnce() -> PlatformPath>(
    bytes: Seq<u8>,
    platform_path: P,
) -> bool {
    bytes.len() > 0 && file_path_bytes_allowed(bytes) ==> platform_path.requires(())
}

#[verifier::prophetic]
pub open spec fn file_path_value_rule<P: FnOnce() -> PlatformPath>(
    bytes: Seq<u8>,
    platform_path: P,
    accepted: bool,
) -> bool {
    if !file_path_bytes_allowed(bytes) {
        !accepted
    } else if bytes.len() == 0 {
        accepted
    } else {
        exists |observation: PlatformPath| #[trigger] platform_path.ensures((), observation)
            && accepted == (matches!(observation, PlatformPath::RelativeNormal { unchanged: true }))
    }
}

pub open spec fn file_slash_spelling_rule(bytes: Seq<u8>) -> bool {
    &&& bytes.len() > 0
    &&& bytes[bytes.len() - 1] != b'/'
    &&& (forall |i: int| 0 <= i < bytes.len() && (i == 0 || bytes[i - 1] == b'/') ==> {
        let byte = #[trigger] bytes[i];
        byte != b'/' && (byte != b'.' || (i + 1 < bytes.len() && bytes[i + 1] != b'/'))
    })
}

pub open spec fn last_file_slash_rule(bytes: Seq<u8>, result: Option<usize>) -> bool {
    match result {
        Some(index) => {
            &&& index < bytes.len()
            &&& bytes[index as int] == b'/'
            &&& forall |later: int| index < later < bytes.len() ==> #[trigger] bytes[later] != b'/'
        },
        None => forall |index: int| 0 <= index < bytes.len() ==> #[trigger] bytes[index] != b'/',
    }
}

pub open spec fn file_leaf_position(text: Seq<char>, extent: int, index: int) -> bool {
    0 <= index < extent
        && forall |later: int| index <= later < extent ==> #[trigger] text[later] != '/'
}

pub open spec fn file_leaf_nonblank_at(text: Seq<char>, extent: int) -> bool {
    exists |index: int| file_leaf_position(text, extent, index) && !(#[trigger] text[index]).is_whitespace()
}

pub open spec fn file_leaf_clean_at(text: Seq<char>, extent: int) -> bool {
    forall |index: int| file_leaf_position(text, extent, index) ==> !file_control_scalar(#[trigger] text[index])
}

pub open spec fn file_leaf_content_rule(text: Seq<char>) -> bool {
    file_leaf_nonblank_at(text, text.len() as int) && file_leaf_clean_at(text, text.len() as int)
}

pub open spec fn file_leaf_progress(text: Seq<char>, remaining: Seq<char>, nonblank: bool, clean: bool) -> bool {
    let used = text.len() - remaining.len();
    &&& 0 <= used
    &&& remaining =~= text.skip(used)
    &&& nonblank == file_leaf_nonblank_at(text, used)
    &&& clean == file_leaf_clean_at(text, used)
}

pub open spec fn file_parent_end(path: Seq<u8>, end: usize) -> bool {
    last_file_slash_rule(path, Some(end)) || (end == 0 && last_file_slash_rule(path, None))
}

pub open spec fn file_same_parent_rule(source: Seq<u8>, destination: Seq<u8>) -> bool {
    exists |end: usize| #[trigger] file_parent_end(source, end) && #[trigger] file_parent_end(destination, end)
        && (forall |index: int| 0 <= index < end ==> #[trigger] source[index] == destination[index])
}

pub open spec fn file_leaf_length_rule(path: Seq<u8>) -> bool {
    ||| last_file_slash_rule(path, None) && path.len() <= 255
    ||| exists |index: usize| #[trigger] last_file_slash_rule(path, Some(index))
        && path.len() - (index as int + 1) <= 255
}

#[verifier::prophetic]
pub open spec fn file_rename_probes_ready<P: FnOnce() -> bool>(source: &str, admissible_paths: P) -> bool {
    source.spec_bytes().len() > 0 ==> admissible_paths.requires(())
}

#[verifier::prophetic]
pub open spec fn file_rename_value_rule<P: FnOnce() -> bool>(
    source: &str,
    destination: &str,
    admissible_paths: P,
    accepted: bool,
) -> bool {
    let source_bytes = source.spec_bytes();
    let destination_bytes = destination.spec_bytes();
    let suitable = file_slash_spelling_rule(source_bytes)
        && file_slash_spelling_rule(destination_bytes)
        && file_same_parent_rule(source_bytes, destination_bytes)
        && source@ != destination@
        && file_leaf_length_rule(destination_bytes)
        && file_leaf_content_rule(destination@);
    if source_bytes.len() == 0 {
        !accepted
    } else {
        admissible_paths.ensures((), false) && !accepted
            || admissible_paths.ensures((), true) && accepted == suitable
    }
}

}
