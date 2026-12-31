use cma_runtime::attachment_publication_plan::*;

use vstd::prelude::*;

verus! {

pub fn check_home() {
    let root = Some(b"/".as_slice());
    let home = Some(b"home".as_slice());
    let cma = Some(b"cma".as_slice());
    let exact = attachment_home_config([root, home, cma, None], &Some(7u64));
    let no_identity = attachment_home_config([root, home, cma, None], &None::<u64>);
    let nested = attachment_home_config([root, home, cma, home], &Some(7u64));
    assert(exact && !no_identity && !nested); // checks attachment_home_config_rule as publication-home with attachment_publication_plan_client::check_home in attachment_publication_plan::attachment_home_config_contract
}

pub fn check_mount() {
    let exact = attachment_mount_row([None, None, None, Some("/elsewhere"), Some("/home")]);
    let wrong = attachment_mount_row([None, None, None, Some("/home"), Some("/other")]);
    let missing = attachment_mount_row([None; 5]);
    assert(exact && !wrong && !missing); // checks attachment_mount_row_rule as publication-mount with attachment_publication_plan_client::check_mount in attachment_publication_plan::attachment_mount_row_contract
}

pub fn check_gate() {
    let valid = attachment_upload_gate::<u64>(Ok(()));
    let invalid = attachment_upload_gate(Err(9u64));
    assert(valid is Ok && (invalid matches Err(text) && text@ == "attachment metadata or content is invalid"@)); // checks attachment_upload_gate_rule as publication-gate with attachment_publication_plan_client::check_gate in attachment_publication_plan::attachment_upload_gate_contract
}

pub fn check_destination() {
    let parts = attachment_destination("sample-agent");
    assert(parts@[0]@ == "attachments"@ && parts@[1]@ == "sample-agent"@); // checks attachment_destination_rule as publication-destination with attachment_publication_plan_client::check_destination in attachment_publication_plan::attachment_destination_contract
}

pub fn check_replay() {
    let missing = attachment_replay::<u64, u64>(Ok(None));
    let matching = attachment_replay::<u64, u64>(Ok(Some(7)));
    let changed = attachment_replay::<u64, u64>(Err(5));
    assert(missing == AttachmentReplay::CreateStage && matching == AttachmentReplay::Return(7u64) && changed == AttachmentReplay::Refuse(5u64)); // checks attachment_replay_rule as publication-replay with attachment_publication_plan_client::check_replay in attachment_publication_plan::attachment_replay_contract
}

pub fn check_stage_files() {
    let files = attachment_stage_files("pic", b"content", b"record");
    assert(files@[0].0@ == "pic"@ && files@[0].1@ == b"content"@ && files@[1].0@ == ".cma-upload.json"@ && files@[1].1@ == b"record"@); // checks attachment_stage_files_rule as publication-stage-files with attachment_publication_plan_client::check_stage_files in attachment_publication_plan::attachment_stage_files_contract
}

pub fn check_publish_effects() {
    let effects = attachment_publish_effects(".upload-stage", "attachment");
    assert((effects@[0] is SyncStage) && (effects@[1] matches AttachmentPublishEffect::Rename { from, to } && from@ == ".upload-stage"@ && to@ == "attachment"@)); // checks attachment_publish_effects_rule as publication-publish-effects with attachment_publication_plan_client::check_publish_effects in attachment_publication_plan::attachment_publish_effects_contract
}

pub fn check_readback() {
    let own = attachment_readback::<u64, u64>(AttachmentReadMode::Published, Ok(Some(7)));
    let lost = attachment_readback::<u64, u64>(AttachmentReadMode::Published, Ok(None));
    let conflict = attachment_readback::<u64, u64>(AttachmentReadMode::Concurrent, Ok(None));
    let refused = attachment_readback::<u64, u64>(AttachmentReadMode::Concurrent, Err(9));
    assert(own == Ok(7u64) && (lost matches Err(AttachmentReadError::Missing(detail)) && detail@ == "attachment publication disappeared"@) && (conflict matches Err(AttachmentReadError::Missing(detail)) && detail@ == "attachment publication conflicts"@) && refused == Err(AttachmentReadError::Read(9u64))); // checks attachment_readback_rule as publication-readback with attachment_publication_plan_client::check_readback in attachment_publication_plan::attachment_readback_contract
}

pub fn check_mkdir() {
    let new = attachment_mkdir(0, 17, 17);
    let existing = attachment_mkdir(-1, 17, 17);
    let refused = attachment_mkdir(-1, 13, 17);
    assert(new == AttachmentMkdir::SyncParent && existing == AttachmentMkdir::UseExisting && refused == AttachmentMkdir::Refuse); // checks attachment_mkdir_rule as publication-mkdir with attachment_publication_plan_client::check_mkdir in attachment_publication_plan::attachment_mkdir_contract
}

pub fn check_stage_open() {
    let ready = attachment_open_stage(0, "stage");
    let refused = attachment_open_stage(-1, "stage");
    assert((ready matches Some(path) && path@ == "stage"@) && refused is None); // checks attachment_open_stage_rule as publication-stage-open with attachment_publication_plan_client::check_stage_open in attachment_publication_plan::attachment_open_stage_contract
}

pub fn check_stage_prefix() {
    let fragments = attachment_stage_prefix("boot", "attachment");
    assert(fragments@[0]@ == ".upload-"@ && fragments@[1]@ == "boot"@ && fragments@[2]@ == "-"@ && fragments@[3]@ == "attachment"@); // checks attachment_stage_prefix_rule as publication-stage-prefix with attachment_publication_plan_client::check_stage_prefix in attachment_publication_plan::attachment_stage_prefix_contract
}

pub fn check_record() {
    let fields = attachment_record("sandbox", "agent", "attachment", "picture", "image/png", 7, "digest");
    assert(fields.schema == 1 && fields.sandbox@ == "sandbox"@ && fields.agent@ == "agent"@ && fields.attachment@ == "attachment"@ && fields.name@ == "picture"@ && fields.media@ == "image/png"@ && fields.size == 7 && fields.sha256@ == "digest"@); // checks attachment_record_rule as publication-record with attachment_publication_plan_client::check_record in attachment_publication_plan::attachment_record_contract
}

pub fn check_payload_open() {
    let options = attachment_payload_open(1, 64, 128);
    assert((1i32 | (64i32 | 128i32)) == 193i32) by (bit_vector);
    assert(options == (193i32, 384u16)); // checks attachment_payload_open_rule as publication-payload-open with attachment_publication_plan_client::check_payload_open in attachment_publication_plan::attachment_payload_open_contract
}

pub fn check_write_effects() {
    let effects = attachment_file_effects(b"bytes");
    assert((effects@[0] matches AttachmentWriteEffect::Write(bytes) && bytes@ == b"bytes"@) && effects@[1] is SyncFile); // checks attachment_file_effects_rule as publication-write-effects with attachment_publication_plan_client::check_write_effects in attachment_publication_plan::attachment_file_effects_contract
}

pub fn check_open_directory() {
    let open = attachment_open_directory::<u64, u64>(AttachmentDirectoryRole::Home, Ok(7));
    let home = attachment_open_directory::<u64, u64>(AttachmentDirectoryRole::Home, Err(9));
    let child = attachment_open_directory::<u64, u64>(AttachmentDirectoryRole::Child, Err(9));
    assert(open == Ok(7u64) && (home matches Err(text) && text@ == "attachment home is not a real directory"@) && (child matches Err(text) && text@ == "attachment directory is missing or linked"@)); // checks attachment_open_directory_rule as publication-open-directory with attachment_publication_plan_client::check_open_directory in attachment_publication_plan::attachment_open_directory_contract
}

}
