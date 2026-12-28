use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub closed spec fn key_id_bytes(value: &OpaqueId) -> Seq<u8> {
    (&*value.0).spec_bytes()
}

pub closed spec fn key_digest_bytes(value: &Digest) -> Seq<u8> {
    (&*value.0).spec_bytes()
}

pub open spec fn key_id_bytes_result(value: &OpaqueId, bytes: &[u8]) -> bool {
    bytes@ == key_id_bytes(value)
}

pub open spec fn key_digest_bytes_result(value: &Digest, bytes: &[u8]) -> bool {
    bytes@ == key_digest_bytes(value)
}

}
