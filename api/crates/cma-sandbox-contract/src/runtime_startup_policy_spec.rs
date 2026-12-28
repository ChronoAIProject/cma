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

pub open spec fn running_image_rule(running_image: &str, manifest: &str, config: &str) -> bool {
    let image = running_image.spec_bytes();
    let manifest_prefix = b"docker-pullable://"@;
    let containerd_prefix = b"containerd://"@;
    let docker_prefix = b"docker://"@;
    let manifest_offset = if image_bytes_match_at_rule(image, 0, manifest_prefix) {
        manifest_prefix.len() as int
    } else {
        0
    };
    let config_offset = if image_bytes_match_at_rule(image, 0, containerd_prefix) {
        containerd_prefix.len() as int
    } else if image_bytes_match_at_rule(image, 0, docker_prefix) {
        docker_prefix.len() as int
    } else {
        0
    };
    let manifest = manifest.spec_bytes();
    let config = config.spec_bytes();
    (image.len() - manifest_offset == manifest.len()
        && image_bytes_match_at_rule(image, manifest_offset, manifest))
        || (image.len() - config_offset == config.len()
            && image_bytes_match_at_rule(image, config_offset, config))
}

}
