use cma_runtime_wire::agent_filesystem::{
    AgentFileDeleteRequest, AgentFileListRequest, AgentFileReadRequest, AgentFileRenameRequest,
    AgentFileWriteRequest,
};
use cma_sandbox_adapter::codex_filesystem::*;

#[test]
fn codex_filesystem_protection() {
    let original_paths = vec!["fixture".to_owned(), ".codex/auth.json".to_owned()];
    let expected_paths = vec![
        "fixture".to_owned(),
        ".codex/auth.json".to_owned(),
        ".codex/auth.json".to_owned(),
        "cma/.codex/auth.json".to_owned(),
    ];
    let list = AgentFileListRequest {
        owner_access: false,
        protected_paths: original_paths.clone(),
        sandbox_id: "sandbox".into(),
        runtime_generation: 2,
        boot_id: "boot".into(),
        path: String::new(),
    };
    let read = AgentFileReadRequest {
        owner_access: false,
        protected_paths: original_paths.clone(),
        sandbox_id: "sandbox".into(),
        runtime_generation: 2,
        boot_id: "boot".into(),
        home_identity: Some("retained-home".into()),
        path: "document".into(),
        max_bytes: 513,
    };
    let write = AgentFileWriteRequest {
        owner_access: false,
        protected_paths: original_paths.clone(),
        sandbox_id: "sandbox".into(),
        runtime_generation: 2,
        boot_id: "boot".into(),
        path: "document".into(),
        expected_sha256: Some("expected-digest".into()),
        content_base64: "aGk=".into(),
        directory: false,
    };
    let rename = AgentFileRenameRequest {
        owner_access: false,
        protected_paths: original_paths.clone(),
        sandbox_id: "sandbox".into(),
        runtime_generation: 2,
        boot_id: "boot".into(),
        path: "document".into(),
        new_path: "renamed".into(),
    };
    let delete = AgentFileDeleteRequest {
        owner_access: false,
        protected_paths: original_paths.clone(),
        sandbox_id: "sandbox".into(),
        runtime_generation: 2,
        boot_id: "boot".into(),
        path: "directory".into(),
        recursive: true,
    };
    assert_eq!(
        protected_list(&list),
        AgentFileListRequest {
            protected_paths: expected_paths.clone(),
            ..list.clone()
        },
    );
    assert_eq!(
        protected_read(&read),
        AgentFileReadRequest {
            protected_paths: expected_paths.clone(),
            ..read.clone()
        },
    );
    assert!(
        protected_write(&write)
            == AgentFileWriteRequest {
                protected_paths: expected_paths.clone(),
                ..write.clone()
            },
    );
    assert_eq!(
        protected_rename(&rename),
        AgentFileRenameRequest {
            protected_paths: expected_paths.clone(),
            ..rename.clone()
        },
    );
    assert_eq!(
        protected_delete(&delete),
        AgentFileDeleteRequest {
            protected_paths: expected_paths,
            ..delete.clone()
        },
    );
    assert_eq!(list.protected_paths, original_paths);
    assert_eq!(read.protected_paths, original_paths);
    assert_eq!(write.protected_paths, original_paths);
    assert_eq!(rename.protected_paths, original_paths);
    assert_eq!(delete.protected_paths, original_paths);

    let list = AgentFileListRequest {
        owner_access: true,
        ..list
    };
    let read = AgentFileReadRequest {
        owner_access: true,
        ..read
    };
    let write = AgentFileWriteRequest {
        owner_access: true,
        ..write
    };
    let rename = AgentFileRenameRequest {
        owner_access: true,
        ..rename
    };
    let delete = AgentFileDeleteRequest {
        owner_access: true,
        ..delete
    };
    assert_eq!(protected_list(&list), list);
    assert_eq!(protected_read(&read), read);
    assert!(protected_write(&write) == write);
    assert_eq!(protected_rename(&rename), rename);
    assert_eq!(protected_delete(&delete), delete);
}
