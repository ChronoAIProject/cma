use super::*;

const DIGEST: &str = "v1:0000000000000000000000000000000000000000000000000000000000000000";
const NONCE: &str = "ABCDEFGHIJKLMNOP";

#[test]
fn read_identity_boundaries() {
    assert_eq!(
        open_read_fields(Some("id"), Some(DIGEST), Some(NONCE)),
        Ok(("id", DIGEST, NONCE))
    );
    assert_eq!(
        open_read_fields(None, None, None),
        Err(ReadOpenRefusal::Session)
    );
    assert_eq!(
        open_read_fields(Some("id"), None, None),
        Err(ReadOpenRefusal::Binding)
    );
    assert_eq!(
        open_read_fields(Some("id"), Some(DIGEST), Some("short")),
        Err(ReadOpenRefusal::Challenge)
    );
    let fits = "é".repeat(128);
    let oversize = "é".repeat(129);
    assert_eq!(open_read_session(Some(&fits)), Some(fits.as_str()));
    assert_eq!(open_read_session(Some(&oversize)), None);
    assert_eq!(open_read_binding(Some(DIGEST)), Some(DIGEST));
    assert_eq!(open_read_binding(Some("v1:foo")), None);
    assert_eq!(open_read_challenge(Some(NONCE)), Some(NONCE));
    assert_eq!(open_read_challenge(Some("short")), None);
}

#[test]
fn binding_boundaries() {
    assert_eq!(
        open_binding_inventory::<u8>(BindingInventory::Absent),
        Some(&[][..])
    );
    assert_eq!(
        open_binding_inventory::<u8>(BindingInventory::Malformed),
        None
    );
    assert_eq!(
        open_binding_inventory(BindingInventory::Array(&[1; 32])),
        Some(&[1; 32][..])
    );
    assert_eq!(
        open_binding_inventory(BindingInventory::Array(&[1; 33])),
        None
    );
    assert!(open_binding_encoded_size(65_536));
    assert!(!open_binding_encoded_size(65_537));
    assert!(match_sent_server(None, None));
    assert!(match_sent_server(Some("same"), Some("same")));
    assert!(!match_sent_server(Some("same"), Some("other")));
    let sent = [("exact", &42u8), ("other", &74u8)];
    assert_eq!(
        open_server_observation(Some("exact"), &[], &sent),
        Some(&42)
    );
    assert_eq!(
        open_server_observation(Some("exact"), &["exact"], &sent),
        None
    );
    assert_eq!(open_server_observation(Some("unknown"), &[], &sent), None);
    assert_eq!(matching_open_config("/repo", "/repo", Some(7)), Some(7));
    assert_eq!(matching_open_config("/repo", "/other", Some(7)), None);
    assert!(matches!(
        open_inventory_evidence(Some(&7)),
        OpenInventoryEvidence::Read(&7)
    ));
    assert!(matches!(
        open_inventory_evidence::<u8>(None),
        OpenInventoryEvidence::Refuse
    ));
    assert_eq!(open_advance_evidence(Some(&7), true), Some(&7));
    assert_eq!(open_advance_evidence(Some(&7), false), None);
    let expected = || SessionVersion {
        instance: 5,
        generation: 7,
    };
    let probe = |instance, generation, cwd| BoundOpenProbe {
        exists: true,
        closing: false,
        version: SessionVersion {
            instance,
            generation,
        },
        cwd,
    };
    assert!(open_bound_probe(
        expected(),
        "/repo",
        probe(5, 7, Some("/repo"))
    ));
    assert!(!open_bound_probe(
        expected(),
        "/repo",
        probe(5, 8, Some("/repo"))
    ));
    assert!(!open_bound_probe(
        expected(),
        "/repo",
        probe(5, 7, Some("/other"))
    ));
}

#[test]
fn ticket_boundaries() {
    let target = |ticket_id| QueuedTarget {
        ticket_id,
        session_id: "session".to_string(),
        instance_id: 4,
        generation: 2,
        invalid: false,
    };
    let queued = [target(3), target(11), target(11)];
    assert_eq!(queued_ticket_index(&queued, 11), Some(1));
    assert_eq!(queued_ticket_index(&queued, 12), None);
    assert_eq!(
        open_queue_binding(Some("session"), Some(11)),
        Some(("session", 11))
    );
    assert_eq!(open_queue_binding(Some("session"), None), None);
    assert!(matches!(
        open_ticket_reservation(Some("session"), 11),
        TicketReservation::Targeted {
            session: "session",
            ticket: 11
        }
    ));
    assert!(matches!(
        open_ticket_reservation(None, 11),
        TicketReservation::Untargeted
    ));
}
