use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn permission_locator_encoding(before: Seq<u8>, after: Seq<u8>, locator: Seq<u8>) -> bool {
    after =~= before + b"chrono-hosted-permission-v1\0"@ + locator
}

}
