pub(crate) use cmaeg_console::console::pages::forms::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::{attach_form::submitted, test_support::record};

    #[test]
    fn a_re_rendered_raw_form_keeps_typed_values_but_never_a_secret() {
        let kept = submitted(
            b"type=telegram&bot_id=%22%3E%3Cimg+src%3Dx%3E&telegram_bot_token=token-value&admission=scoped&groups=all",
        );
        let html = render(&record(1), "csrf-value", 7, Some(&kept), Some("Refused."));
        assert!(html.contains("value=\"&quot;&gt;&lt;img src=x&gt;\""));
        assert!(!html.contains("<img"));
        assert!(!html.contains("token-value"));
        assert!(html.contains("<option value=\"scoped\" selected>"));
        assert_eq!(html.matches("Refused.").count(), 1);
        assert_eq!(
            html.matches("name=\"expected_version\" value=\"7\"")
                .count(),
            3
        );
        assert_eq!(
            html.matches("type=\"password\" autocomplete=\"off\" value=\"\"")
                .count(),
            4
        );
    }
}
