use soranix_core::storage::{detect_portable, write_private_file};
use std::fs;

#[test]
fn private_writes_are_complete_and_cleanup_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data/settings.json");
    write_private_file(&file, b"initial").unwrap();
    std::thread::scope(|scope| {
        for value in 1..=8 {
            let path = &file;
            scope.spawn(move || write_private_file(path, &vec![value; 65536]).unwrap());
        }
    });
    let data = fs::read(&file).unwrap();
    assert_eq!(data.len(), 65536);
    assert!(data.iter().all(|b| *b == data[0]));
    let parent = file.parent().unwrap();
    fs::create_dir(parent.join("occupied")).unwrap();
    assert!(write_private_file(&parent.join("occupied"), b"test").is_err());
    assert_eq!(fs::read_dir(parent).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn new_directories_and_private_files_are_owner_only() {
    use soranix_core::storage::AppPaths;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_testing(dir.path().into(), dir.path().join("user"));
    paths.ensure_user_dirs().unwrap();
    let file = paths.user_data.join("settings.json");
    write_private_file(&file, b"test").unwrap();
    for path in [&paths.user_data, &paths.temp_dir, &file] {
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
fn portable_probe_leaves_existing_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir(&data).unwrap();
    let existing = data.join(".soranix-write-probe");
    fs::write(&existing, b"keep").unwrap();
    let exe = dir.path().join("soranix-app");
    assert_eq!(detect_portable(Some(&exe), true).unwrap().0, data);
    assert_eq!(fs::read(existing).unwrap(), b"keep");
}
