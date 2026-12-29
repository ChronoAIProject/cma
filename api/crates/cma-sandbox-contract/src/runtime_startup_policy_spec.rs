use vstd::string::StringSliceAdditionalSpecFns;

pub use image_matching::image_bytes_match_at as check_image_bytes_at;
pub use image_matching::{image_bytes_agree, image_bytes_match_at_rule};

verus! {

pub open spec fn startup_readback_matches(
    expected: RetainedStartupPolicyExpectation,
    version: &str,
    recovery: bool,
    matches: bool,
) -> bool {
    matches == match expected {
        RetainedStartupPolicyExpectation::HistoricalJournal { enabled } => recovery == enabled,
        RetainedStartupPolicyExpectation::Contract4 => version@ == "4"@ && !recovery,
    }
}

// Manifest and config observations use distinct provider transport spellings.
// An unqualified observation may match either identity, except when it uses a
// transport prefix reserved for that identity.
pub open spec fn exact_identity(image: Seq<u8>, identity: Seq<u8>, prefix: Seq<u8>) -> bool {
    &&& image.len() == prefix.len() + identity.len()
    &&& image_bytes_match_at_rule(image, 0, prefix)
    &&& image_bytes_match_at_rule(image, prefix.len() as int, identity)
}

pub open spec fn running_image_rule(running_image: &str, manifest: &str, config: &str) -> bool {
    let image = running_image.spec_bytes();
    let manifest = manifest.spec_bytes();
    let config = config.spec_bytes();
    let pullable = b"docker-pullable://"@;
    let containerd = b"containerd://"@;
    let docker = b"docker://"@;
    ||| exact_identity(image, manifest, pullable)
    ||| (!image_bytes_match_at_rule(image, 0, pullable)
        && image.len() == manifest.len() && image_bytes_match_at_rule(image, 0, manifest))
    ||| exact_identity(image, config, containerd)
    ||| (!image_bytes_match_at_rule(image, 0, containerd)
        && exact_identity(image, config, docker))
    ||| (!image_bytes_match_at_rule(image, 0, containerd)
        && !image_bytes_match_at_rule(image, 0, docker)
        && image.len() == config.len() && image_bytes_match_at_rule(image, 0, config))
}

}
