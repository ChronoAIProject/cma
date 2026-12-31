use cma_core_store::sealed_retirement_discovery::rules::{
    retirement_page_checkpoint, retirement_page_key, retirement_page_mode, RetirementPageKey,
    RetirementPageMode,
};

#[test]
fn retirement_scan_uses_the_original_scope_and_boundary() {
    assert_eq!(
        retirement_page_mode(0, 200, true, true),
        RetirementPageMode::Invalid
    );
    assert_eq!(
        retirement_page_mode(200, 200, false, true),
        RetirementPageMode::Invalid
    );
    assert_eq!(
        retirement_page_mode(201, 200, true, false),
        RetirementPageMode::Invalid
    );
    assert_eq!(
        retirement_page_mode(200, 200, true, true),
        RetirementPageMode::Empty
    );
    assert_eq!(
        retirement_page_mode(200, 200, true, false),
        RetirementPageMode::Scan
    );
    assert_eq!(retirement_page_key(None), RetirementPageKey::StringId);
    assert_eq!(
        retirement_page_key(Some("sbx_previous")),
        RetirementPageKey::After("sbx_previous")
    );
    assert!(!retirement_page_checkpoint(49, 50));
    assert!(retirement_page_checkpoint(50, 50));
    assert!(!retirement_page_checkpoint(51, 50));
}
