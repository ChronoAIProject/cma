use cma_platform::managed_prompt::{managed_guidance_prefix, managed_prompt_owner_start};

#[test]
fn managed_prompt_preserves_the_exact_owner_text() {
    let original = "préface\n\nlonger\n\nowner λ";
    let prior = ["ignored".to_owned(), "préface\n\nlonger".to_owned(), "préface".to_owned()];

    let start = managed_prompt_owner_start(original.as_bytes(), "préface".as_bytes(), &prior);
    assert_eq!(&original[start..], "owner λ");
    let start = managed_prompt_owner_start(original.as_bytes(), "préface\n\nlonger".as_bytes(), &[]);
    assert_eq!(&original[start..], "owner λ");
    assert_eq!(managed_guidance_prefix(b"guide", b"guide"), Some(5));
    assert_eq!(managed_guidance_prefix(b"guide\n\nowner", b"guide"), Some(7));
    assert_eq!(managed_guidance_prefix(b"guide\nowner", b"guide"), None);
    assert_eq!(managed_guidance_prefix(b"guide\r\nowner", b"guide"), None);
    assert_eq!(managed_guidance_prefix(b"other\n\nowner", b"guide"), None);
    assert_eq!(managed_prompt_owner_start(b"owner", b"guide", &prior), 0);
    assert_eq!(managed_prompt_owner_start(b"guide", b"guide", &[]), 5);
}

#[test]
fn managed_prompt_separator_keeps_owner_text() {
    use cma_platform::managed_prompt::managed_prompt_separator;

    assert_eq!(managed_prompt_separator(""), "");
    assert_eq!(managed_prompt_separator("owner λ"), "\n\n");
    assert_eq!(managed_prompt_separator(" "), "\n\n");
}
