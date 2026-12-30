use cma_kit_mongo::private_artifact::{publish, read, read_ceiling, same_file};
use std::os::unix::fs::{symlink, PermissionsExt};

const MAX_REQUEST: u64 = 256 * 1024;

#[test]
fn census_private_artifacts_never_overwrite_or_follow_file_aliases() {
    let root = std::env::temp_dir().join(format!("cma-census-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = root.join("request.json");
    publish(&file, b"private fixture").unwrap();
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(read(&file, MAX_REQUEST).unwrap(), b"private fixture");
    assert!(publish(&file, b"replacement").is_err());
    assert_eq!(read(&file, MAX_REQUEST).unwrap(), b"private fixture");
    let alias = root.join("alias.json");
    symlink(&file, &alias).unwrap();
    assert!(read(&alias, MAX_REQUEST).is_err());
    assert!(publish(&alias, b"replacement").is_err());
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(read(&file, MAX_REQUEST).is_err());
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let hard_link = root.join("linked.json");
    std::fs::hard_link(&file, &hard_link).unwrap();
    assert!(read(&file, MAX_REQUEST).is_err());
    std::fs::remove_file(hard_link).unwrap();
    assert_eq!(read(&file, 15).unwrap(), b"private fixture");
    assert!(read(&file, 14).is_err());
    assert!(read(std::path::Path::new("request.json"), MAX_REQUEST).is_err());
    std::fs::write(&file, vec![0; MAX_REQUEST as usize + 1]).unwrap();
    assert!(read(&file, MAX_REQUEST).is_err());
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(publish(&root.join("output.json"), b"private").is_err());
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(read_ceiling(0), 1);
    assert_eq!(read_ceiling(u64::MAX), u64::MAX);
    assert!(same_file((1, 2), (1, 2)));
    assert!(!same_file((1, 2), (2, 2)));
}
