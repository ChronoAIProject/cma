pub fn fixtures() -> [(&'static str, &'static [u8]); 2] {
    [
        (
            "video/mp4",
            include_bytes!("../../tests/fixtures/whatsapp-outbound/whatsapp-baseline.mp4"),
        ),
        (
            "video/3gpp",
            include_bytes!("../../tests/fixtures/whatsapp-outbound/whatsapp-baseline-aac.3gp"),
        ),
    ]
}
