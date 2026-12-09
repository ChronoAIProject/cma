use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};

pub(crate) use cmaeg_console::console::pages::layout::{owner_label, Frame, PERSONAL};

pub(crate) fn render(
    frame: &Frame<'_>,
    status: StatusCode,
    title: &str,
    head: &str,
    body: &str,
) -> Response {
    let (prefix, suffix) = cmaeg_console::console::pages::layout::chrome(
        crate::console::headers::STYLE,
        frame,
        title,
        head,
    );
    let html = format!("{prefix}{body}{suffix}");
    (status, Html(html)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::session::{Flash, OrgChoice, OwnerSelection};

    fn org(id: &str, name: &str, admin: bool) -> OrgChoice {
        OrgChoice {
            id: id.into(),
            name: name.into(),
            admin,
        }
    }

    async fn body(frame: &Frame<'_>, content: &str) -> String {
        let response = render(frame, StatusCode::OK, "Console", "", content);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn the_switcher_offers_admin_organizations_and_disables_the_rest() {
        let orgs = [org("org-a", "Org <A>", true), org("org-b", "Org B", false)];
        let selected = OwnerSelection::Organization("org-a".into());
        let flash = Flash::AdminEnded {
            organization: "org-b".into(),
        };
        let page = body(
            &Frame {
                subject: "…lice",
                selected: &selected,
                orgs: &orgs,
                owner_csrf: "owner-token",
                logout_csrf: "logout-token",
                flash: Some(&flash),
            },
            "<h1>Main</h1>",
        )
        .await;
        assert!(page.contains("<option value=\"personal\">Personal</option>"));
        assert!(page.contains("<option value=\"org-a\" selected>Org &lt;A&gt;</option>"));
        assert!(
            page.contains("<option value=\"org-b\" disabled>Org B (Admin role required)</option>")
        );
        assert!(page.contains("Your admin access to Org B has ended"));
        assert!(page.contains("<h1>Main</h1>"));
        assert!(!page.contains("<script>"));
        assert!(page.contains(
            "action=\"/console/owner\"><input type=\"hidden\" name=\"csrf\" value=\"owner-token\">"
        ));
        assert!(page.contains("action=\"/console/logout\"><input type=\"hidden\" name=\"csrf\" value=\"logout-token\">"));
        assert_eq!(
            owner_label(&selected, &orgs),
            "organization Org <A>",
            "the label is escaped where it is rendered"
        );
    }

    #[tokio::test]
    async fn an_unlisted_selection_stays_visible_with_its_notice() {
        let selected = OwnerSelection::Organization("org-z".into());
        let page = body(
            &Frame {
                subject: "…lice",
                selected: &selected,
                orgs: &[],
                owner_csrf: "c",
                logout_csrf: "c",
                flash: Some(&Flash::OwnerRefused),
            },
            "",
        )
        .await;
        assert!(page.contains("<option value=\"org-z\" selected>org-z</option>"));
        assert!(page.contains("That owner could not be selected."));
        assert_eq!(
            owner_label(&OwnerSelection::Personal, &[]),
            "your personal account"
        );
    }
}
