verus! {

pub closed spec fn opaque_id_text(id: &OpaqueId) -> Seq<char> {
    (&*id.0)@
}

pub closed spec fn digest_text(digest: &Digest) -> Seq<char> {
    (&*digest.0)@
}

pub open spec fn opaque_id_as_str_rule(id: &OpaqueId, text: &str) -> bool {
    text@ == opaque_id_text(id)
}

pub open spec fn digest_as_str_rule(digest: &Digest, text: &str) -> bool {
    text@ == digest_text(digest)
}

}
