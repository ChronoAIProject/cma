use cma_sandbox_ops::lifecycle_guidance_rules::*;

#[test]
fn guidance_version_rule() {
    assert_eq!(
        guidance_version(false, false, false, false, false, false),
        GuidanceVersion::V3
    );
    assert_eq!(
        guidance_version(true, true, false, false, false, false),
        GuidanceVersion::V5
    );
    assert_eq!(
        guidance_version(true, true, true, true, true, true),
        GuidanceVersion::V9
    );
}
#[test]
fn guidance_prepared_aligned_rule() {
    assert!(!guidance_prepared_aligned(false, false));
    assert!(guidance_prepared_aligned(false, true));
    assert!(guidance_prepared_aligned(true, false));
}
#[test]
fn guidance_revision_rule() {
    assert_eq!(guidance_revision(&[(true, 5), (true, 12)]), Some(5));
    assert_eq!(guidance_revision(&[(false, 5), (true, 12)]), Some(12));
    assert_eq!(guidance_revision(&[(false, 5)]), None);
}
#[test]
fn guidance_owner_suffix_rule() {
    assert_eq!(guidance_owner_suffix(true, None), Some(""));
    assert_eq!(
        guidance_owner_suffix(false, Some("  owner\n")),
        Some("  owner\n")
    );
    assert_eq!(guidance_owner_suffix(false, None), None);
}
#[test]
fn guidance_composition_rule() {
    assert_eq!(
        guidance_composition(false, false),
        GuidanceComposition::OwnerOnly
    );
    assert_eq!(
        guidance_composition(true, true),
        GuidanceComposition::ManagedOnly
    );
    assert_eq!(
        guidance_composition(true, false),
        GuidanceComposition::ManagedAndOwner
    );
}
#[test]
fn guidance_authority_rule() {
    assert_eq!(
        guidance_authority(Some("captured"), 1, Some("live"), None, "base"),
        Some("captured")
    );
    assert_eq!(
        guidance_authority(None, 1, Some("live"), None, "base"),
        Some("base")
    );
    assert_eq!(
        guidance_authority(None, 0, Some("live"), Some("profile"), "base"),
        Some("live")
    );
    assert_eq!(
        guidance_authority(None, 0, None, Some("profile"), "base"),
        Some("profile")
    );
    assert_eq!(guidance_authority(None, 0, None, None, "base"), None);
}
#[test]
fn guidance_pinned_rule() {
    assert!(guidance_pinned(true, false));
    assert!(!guidance_pinned(true, true));
    assert!(!guidance_pinned(false, false));
}
#[test]
fn guidance_prepared_prompt_rule() {
    assert!(guidance_prepared_prompt(true, false, false, false));
    assert!(guidance_prepared_prompt(false, true, false, false));
    assert!(guidance_prepared_prompt(false, false, true, false));
    assert!(guidance_prepared_prompt(false, false, false, true));
    assert!(!guidance_prepared_prompt(false, false, false, false));
}

#[test]
fn exact_separators_preserve_owner_bytes() {
    use cma_sandbox_ops::lifecycle_guidance::{compose_managed, managed_v9, split_managed};
    let managed = managed_v9();
    let owner = "  Preserve exact spaces.\n";
    let prompt = compose_managed(Some(managed), owner);
    assert_eq!(prompt, format!("{managed}\n\n{owner}"));
    assert_eq!(split_managed(&prompt), (Some(managed), owner));
    assert_eq!(split_managed(managed), (Some(managed), ""));
    let wrong_separator = format!("{managed}\n{owner}");
    assert_eq!(
        split_managed(&wrong_separator),
        (None, wrong_separator.as_str())
    );
    assert_eq!(compose_managed(None, owner), owner);
}

#[test]
fn prepared_revisions_preserve_exact_bytes() {
    use cma_sandbox_ops::lifecycle_guidance::*;
    use sha2::{Digest, Sha256};
    assert_eq!(
        format!("{:x}", Sha256::digest(GITHUB_API_V1)),
        "51ed3e4469377a625715bc15a4fb0273b4dbe6a3942570bdffe80fa0a002bd25"
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(managed_v3())),
        "8cd8800d0a69f4d1416ddb63a81ec7328bcd6c55d24bd5d3e43ab6f6684e8884"
    );
    assert_eq!(prepared_revision(managed_v3()), Some(5));
    assert_eq!(prepared_revision(managed_v8()), Some(10));
    assert_eq!(prepared_revision(managed_v9()), Some(11));
    assert!(is_prepared_prompt(GITHUB_API_V1));
    let altered = format!("{}\n", managed_v9());
    assert_eq!(prepared_revision(&altered), None);
    assert!(!is_prepared_prompt(&altered));
}

#[test]
fn configured_guidance_keeps_historical_revisions() {
    use cma_sandbox_ops::lifecycle_guidance::{
        configured_guidance, managed_v3, managed_v9, prepared_revision,
    };
    assert_eq!(
        configured_guidance(false, false, false, false, false, false, false),
        managed_v3()
    );
    assert_eq!(
        configured_guidance(true, true, true, true, true, true, false),
        managed_v9()
    );
    let public = configured_guidance(false, false, false, false, false, true, true);
    assert_eq!(prepared_revision(public), Some(39));
    assert_eq!(prepared_revision(managed_v9()), Some(11));
    assert_ne!(public, managed_v9());
}

#[test]
fn profile_update_distinguishes_absence_and_empty_guidance() {
    use cma_sandbox_ops::lifecycle_guidance_admission::{
        instruction_update, profile_prompt_update, InstructionUpdate,
    };

    assert_eq!(
        instruction_update(None, Some(7)),
        InstructionUpdate::Keep(Some(7))
    );
    assert_eq!(
        instruction_update(Some(""), Some(7)),
        InstructionUpdate::Existing("", 7)
    );
    assert_eq!(
        instruction_update(Some("managed"), None::<u8>),
        InstructionUpdate::New("managed")
    );
    assert_eq!(profile_prompt_update(None, Some("owner")), None);
    assert_eq!(profile_prompt_update(Some(""), None).as_deref(), Some(""));
    assert_eq!(
        profile_prompt_update(Some("managed"), None).as_deref(),
        Some("managed")
    );
    assert_eq!(
        profile_prompt_update(Some("managed"), Some(" owner\n ")).as_deref(),
        Some("managed\n\n owner\n ")
    );
    assert_eq!(
        profile_prompt_update(Some(""), Some("owner")).as_deref(),
        Some("\n\nowner")
    );
}

#[test]
fn prepared_lookup_keeps_existing_lazy_selection() {
    use cma_sandbox_ops::lifecycle_guidance::managed_v3;
    use cma_sandbox_ops::lifecycle_guidance_admission::prepared_admission_instructions;

    assert_eq!(
        prepared_admission_instructions(false, false, || panic!(
            "configured lookup must remain lazy"
        )),
        managed_v3()
    );
    for (aligned, public_reads) in [(true, false), (false, true), (true, true)] {
        assert_eq!(
            prepared_admission_instructions(aligned, public_reads, || "configured fixture"),
            "configured fixture"
        );
    }
}
