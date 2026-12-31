use cma_runtime::attachment_publication_plan::*;

#[test]
fn attachment_home_config_contract() {
    let root = Some(b"/".as_slice());
    let home = Some(b"home".as_slice());
    let cma = Some(b"cma".as_slice());
    let exact = attachment_home_config([root, home, cma, None], &Some(7u64));
    let no_identity = attachment_home_config([root, home, cma, None], &None::<u64>);
    let nested = attachment_home_config([root, home, cma, home], &Some(7u64));
    assert!(exact && !no_identity && !nested);
}

#[test]
fn attachment_mount_row_contract() {
    let exact = attachment_mount_row([None, None, None, Some("/elsewhere"), Some("/home")]);
    let wrong = attachment_mount_row([None, None, None, Some("/home"), Some("/other")]);
    let missing = attachment_mount_row([None; 5]);
    assert!(exact && !wrong && !missing);
}

#[test]
fn attachment_upload_gate_contract() {
    let valid = attachment_upload_gate::<u64>(Ok(()));
    let invalid = attachment_upload_gate(Err(9u64));
    assert!(valid == Ok(()) && invalid == Err("attachment metadata or content is invalid"));
}

#[test]
fn attachment_destination_contract() {
    let parts = attachment_destination("sample-agent");
    assert!(parts == ["attachments", "sample-agent"]);
}

#[test]
fn attachment_replay_contract() {
    let missing = attachment_replay::<u64, u64>(Ok(None));
    let matching = attachment_replay::<u64, u64>(Ok(Some(7)));
    let changed = attachment_replay::<u64, u64>(Err(5));
    assert!(
        missing == AttachmentReplay::CreateStage
            && matching == AttachmentReplay::Return(7u64)
            && changed == AttachmentReplay::Refuse(5u64)
    );
}

#[test]
fn attachment_stage_files_contract() {
    let files = attachment_stage_files("pic", b"content", b"record");
    assert!(
        files
            == [
                ("pic", b"content".as_slice()),
                (".cma-upload.json", b"record".as_slice())
            ]
    );
}

#[test]
fn attachment_publish_effects_contract() {
    let effects = attachment_publish_effects(".upload-stage", "attachment");
    assert!(
        effects
            == [
                AttachmentPublishEffect::SyncStage,
                AttachmentPublishEffect::Rename {
                    from: ".upload-stage",
                    to: "attachment"
                }
            ]
    );
}

#[test]
fn attachment_readback_contract() {
    let own = attachment_readback::<u64, u64>(AttachmentReadMode::Published, Ok(Some(7)));
    let lost = attachment_readback::<u64, u64>(AttachmentReadMode::Published, Ok(None));
    let conflict = attachment_readback::<u64, u64>(AttachmentReadMode::Concurrent, Ok(None));
    let refused = attachment_readback::<u64, u64>(AttachmentReadMode::Concurrent, Err(9));
    assert!(
        own == Ok(7)
            && lost
                == Err(AttachmentReadError::Missing(
                    "attachment publication disappeared"
                ))
            && conflict
                == Err(AttachmentReadError::Missing(
                    "attachment publication conflicts"
                ))
            && refused == Err(AttachmentReadError::Read(9))
    );
}

#[test]
fn attachment_mkdir_contract() {
    let new = attachment_mkdir(0, 17, 17);
    let existing = attachment_mkdir(-1, 17, 17);
    let refused = attachment_mkdir(-1, 13, 17);
    assert!(
        new == AttachmentMkdir::SyncParent
            && existing == AttachmentMkdir::UseExisting
            && refused == AttachmentMkdir::Refuse
    );
}

#[test]
fn attachment_open_stage_contract() {
    let ready = attachment_open_stage(0, "stage");
    let refused = attachment_open_stage(-1, "stage");
    assert!(ready == Some("stage") && refused.is_none());
}

#[test]
fn attachment_stage_prefix_contract() {
    let fragments = attachment_stage_prefix("boot", "attachment");
    assert!(fragments == [".upload-", "boot", "-", "attachment"]);
}

#[test]
fn attachment_record_contract() {
    let fields = attachment_record(
        "sandbox",
        "agent",
        "attachment",
        "picture",
        "image/png",
        7,
        "digest",
    );
    assert!(
        fields
            == AttachmentRecordFields {
                schema: 1,
                sandbox: "sandbox",
                agent: "agent",
                attachment: "attachment",
                name: "picture",
                media: "image/png",
                size: 7,
                sha256: "digest"
            }
    );
}

#[test]
fn attachment_payload_open_contract() {
    let options = attachment_payload_open(1, 64, 128);
    assert!(options == (193, 0o600));
}

#[test]
fn attachment_file_effects_contract() {
    let effects = attachment_file_effects(b"bytes");
    assert!(
        effects
            == [
                AttachmentWriteEffect::Write(b"bytes"),
                AttachmentWriteEffect::SyncFile
            ]
    );
}

#[test]
fn attachment_open_directory_contract() {
    let open = attachment_open_directory::<u64, u64>(AttachmentDirectoryRole::Home, Ok(7));
    let home = attachment_open_directory::<u64, u64>(AttachmentDirectoryRole::Home, Err(9));
    let child = attachment_open_directory::<u64, u64>(AttachmentDirectoryRole::Child, Err(9));
    assert!(
        open == Ok(7)
            && home == Err("attachment home is not a real directory")
            && child == Err("attachment directory is missing or linked")
    );
}
