use super::*;
use std::{sync::mpsc, time::Duration};
use vc_protocol::{ChangeKind, ErrorCode, LineEnding};

fn fixture() -> (tempfile::TempDir, PathPolicy) {
    let dir = tempfile::tempdir().unwrap();
    let mut policy = PathPolicy::default();
    policy.add_root(dir.path()).unwrap();
    (dir, policy)
}

#[test]
fn path_scope_and_traversal() {
    let (root, policy) = fixture();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("existing")).unwrap();
    for path in [
        outside.path().to_owned(),
        root.path().join("../outside"),
        root.path().join("missing/../child"),
        root.path().join("existing/../child"),
        PathBuf::from("relative"),
    ] {
        assert_eq!(
            policy.resolve(path).unwrap_err().code,
            ErrorCode::PathOutsideWorkspace
        );
    }
    assert_eq!(
        policy.resolve(root.path().join("missing/child")).unwrap(),
        vc_platform::canonicalize(root.path())
            .unwrap()
            .join("missing/child")
    );
}

#[cfg(unix)]
#[test]
fn outside_symlinks_are_rejected() {
    let (root, policy) = fixture();
    let outside = tempfile::tempdir().unwrap();
    let link = root.path().join("link");
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    assert_eq!(
        policy.resolve(link.join("new")).unwrap_err().code,
        ErrorCode::PathOutsideWorkspace
    );
}

#[test]
fn dirs_first_and_case_insensitive() {
    let (root, policy) = fixture();
    fs::create_dir(root.path().join("Zed")).unwrap();
    fs::create_dir(root.path().join("alpha")).unwrap();
    fs::write(root.path().join("Beta"), "").unwrap();
    fs::write(root.path().join("apple"), "").unwrap();
    let names: Vec<_> = policy
        .read_dir(root.path())
        .unwrap()
        .into_iter()
        .map(|item| item.name)
        .collect();
    assert_eq!(names, ["alpha", "Zed", "apple", "Beta"]);
}

#[test]
fn codecs_binary_and_limit() {
    let (root, policy) = fixture();
    let path = root.path().join("test");
    for (bytes, expected, encoding, bom) in [
        (&b"hello\n"[..], "hello\n", "utf-8", false),
        (&b"\xef\xbb\xbfhello"[..], "hello", "utf-8", true),
        (&b"\xff\xfeh\x00i\x00"[..], "hi", "utf-16le", true),
        (&b"\xfe\xff\x00h\x00i"[..], "hi", "utf-16be", true),
        (&b"\x93quoted\x94"[..], "“quoted”", "windows-1252", false),
    ] {
        fs::write(&path, bytes).unwrap();
        let result = policy.read_file(&path, None, None).unwrap();
        assert_eq!(
            (
                result.content.as_str(),
                result.encoding.as_str(),
                result.has_bom
            ),
            (expected, encoding, bom)
        );
        assert_eq!(result.hash, text::hash(bytes));
    }
    fs::write(&path, b"x\0y").unwrap();
    assert_eq!(
        policy.read_file(&path, None, None).unwrap_err().code,
        ErrorCode::BinaryFile
    );
    let error = policy.read_file(&path, Some(2), None).unwrap_err();
    assert_eq!(error.code, ErrorCode::TooLarge);
    assert_eq!(error.details.unwrap()["size"], 3);
}

#[test]
fn atomic_write_conflict_and_force() {
    let (root, policy) = fixture();
    let path = root.path().join("file");
    fs::write(&path, "original").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    }
    let mut request = WriteFileParams {
        path: path.to_str().unwrap().into(),
        content: "updated\r\ntext\n".into(),
        encoding: None,
        has_bom: None,
        expected_hash: Some(text::hash(b"original")),
        force: None,
    };
    fs::write(&path, "changed").unwrap();
    let error = policy.write_file(request.clone()).unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(error.details.unwrap()["diskHash"], text::hash(b"changed"));
    request.force = Some(true);
    policy.write_file(request.clone()).unwrap();
    let result = policy.read_file(&path, None, None).unwrap();
    assert_eq!(result.content, request.content);
    assert_eq!(result.line_ending, LineEnding::Mixed);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    request.encoding = Some("windows-1252".into());
    request.content = "雪".into();
    assert_eq!(
        policy.write_file(request).unwrap_err().code,
        ErrorCode::Unsupported
    );
}

#[test]
fn create_rename_and_permanent_delete() {
    let (root, policy) = fixture();
    let dir = root.path().join("parents/child");
    let from = dir.join("from");
    let to = dir.join("to");
    policy.create_dir(&dir).unwrap();
    assert_eq!(
        policy.create_dir(&dir).unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    policy.create_file(&from).unwrap();
    policy.create_file(&to).unwrap();
    assert_eq!(
        policy.rename(&from, &to).unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    policy.delete(&root.path().join("parents"), true).unwrap();
    assert!(!dir.exists());
}

#[test]
fn watcher_batches_create_and_modify() {
    let (root, _) = fixture();
    let root = vc_platform::canonicalize(root.path()).unwrap();
    let path = root.join("watched.txt");
    let (tx, rx) = mpsc::channel();
    let mut watcher = Watcher::new(move |event| {
        let _ = tx.send(event);
    });
    let id = watcher.watch(&root, true).unwrap();
    let wait_for = |kind| {
        loop {
            let batch = rx.recv_timeout(Duration::from_secs(4)).unwrap();
            assert_eq!(batch.watch_id, id);
            if batch
                .changes
                .iter()
                .any(|change| change.kind == kind && Path::new(&change.path) == path)
            {
                break;
            }
        }
    };
    fs::write(&path, "first").unwrap();
    wait_for(ChangeKind::Created);
    fs::write(&path, "second").unwrap();
    wait_for(ChangeKind::Modified);
    watcher.unwatch(id).unwrap();
}

#[cfg(unix)]
#[test]
fn new_atomic_file_uses_umask() {
    use std::os::unix::fs::PermissionsExt;
    let (root, policy) = fixture();
    let reference = root.path().join("reference");
    let path = root.path().join("written");
    File::create(&reference).unwrap();
    policy
        .write_file(WriteFileParams {
            path: path.to_str().unwrap().into(),
            content: "new".into(),
            encoding: None,
            has_bom: None,
            expected_hash: None,
            force: None,
        })
        .unwrap();
    let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(path), mode(reference));
}

#[test]
fn rejects_renaming_and_deleting_registered_root() {
    let (root, mut policy) = fixture();
    let nested = root.path().join("nested");
    fs::create_dir(&nested).unwrap();
    policy.add_root(&nested).unwrap();
    for error in [
        policy
            .rename(&nested, &root.path().join("moved"))
            .unwrap_err(),
        policy
            .rename(&root.path().join("file"), &nested)
            .unwrap_err(),
        policy.delete(&nested, true).unwrap_err(),
    ] {
        assert_eq!(error.code, ErrorCode::PermissionDenied);
        assert_eq!(error.message, "Cannot delete or rename the workspace root");
    }
    assert!(nested.is_dir());
}

#[test]
fn copy_recurses_and_refuses_overwrites_descendants_and_outside_paths() {
    let (root, policy) = fixture();
    let from = root.path().join("from");
    let to = root.path().join("to");
    fs::create_dir_all(from.join("nested")).unwrap();
    fs::write(from.join("nested/file"), "hello").unwrap();
    policy.copy(&from, &to).unwrap();
    assert_eq!(fs::read_to_string(to.join("nested/file")).unwrap(), "hello");
    assert_eq!(
        policy.copy(&from, &to).unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    assert_eq!(
        policy.copy(&from, &from).unwrap_err().code,
        ErrorCode::InvalidParams
    );
    assert_eq!(
        policy.copy(&from, &from.join("other")).unwrap_err().code,
        ErrorCode::InvalidParams
    );
    let outside = tempfile::tempdir().unwrap();
    assert_eq!(
        policy
            .copy(&from, &outside.path().join("new"))
            .unwrap_err()
            .code,
        ErrorCode::PathOutsideWorkspace
    );
    assert_eq!(
        policy.copy(outside.path(), &to).unwrap_err().code,
        ErrorCode::PathOutsideWorkspace
    );
}

#[cfg(unix)]
#[test]
fn copy_preserves_links_without_reading_the_target() {
    let (root, policy) = fixture();
    let from = root.path().join("link");
    let copied = root.path().join("copied");
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("missing");
    std::os::unix::fs::symlink(&target, &from).unwrap();
    policy.copy(&from, &copied).unwrap();
    assert_eq!(fs::read_link(copied).unwrap(), target);
}

#[test]
fn write_binary_preserves_bytes_and_requires_explicit_overwrite() {
    use vc_protocol::WriteBinaryParams;
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let mut policy = PathPolicy::default();
    policy.add_root(workspace.path()).unwrap();
    let path = workspace.path().join("binary.png");
    let mut params = WriteBinaryParams {
        path: path.display().to_string(),
        data_base64: "AAEC/w==".into(),
        overwrite: false,
    };
    assert_eq!(policy.write_binary(params.clone()).unwrap().size, 4);
    params.data_base64 = "EA==".into();
    assert_eq!(
        policy.write_binary(params.clone()).unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    assert_eq!(std::fs::read(&path).unwrap(), [0, 1, 2, 255]);
    params.overwrite = true;
    policy.write_binary(params.clone()).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), [16]);
    params.path = outside.path().join("outside").display().to_string();
    assert_eq!(
        policy.write_binary(params).unwrap_err().code,
        ErrorCode::PathOutsideWorkspace
    );
}

#[cfg(windows)]
#[test]
fn windows_paths_round_trip_and_lock_preserves_the_original_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = tempfile::tempdir().unwrap();
    let mut policy = PathPolicy::default();
    let root = policy.add_root(temp.path()).unwrap();
    assert!(!root.to_string_lossy().starts_with(r"\\?\"));
    let path = root.join("file.txt");
    std::fs::write(&path, "original").unwrap();
    let legacy = std::fs::canonicalize(&path).unwrap();
    assert_eq!(
        policy.resolve(&legacy).unwrap_err().code,
        ErrorCode::PathOutsideWorkspace
    );
    assert_eq!(
        policy
            .resolve(vc_platform::canonicalize(&legacy).unwrap())
            .unwrap(),
        path
    );
    let current = policy.read_file(&path, None, None).unwrap();

    // Share read/write, but prohibit replacement while the file is held open.
    let locked = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    let request = WriteFileParams {
        path: path.to_string_lossy().into_owned(),
        content: "replacement".into(),
        encoding: None,
        has_bom: None,
        expected_hash: Some(current.hash.clone()),
        force: None,
    };
    let error = policy.write_file(request.clone()).unwrap_err();
    assert_eq!(error.code, vc_protocol::ErrorCode::PermissionDenied);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
    drop(locked);
    policy.write_file(request).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "replacement");
}

#[cfg(windows)]
#[test]
fn rejects_windows_aliases_before_resolving() {
    let (dir, mut policy) = fixture();
    for path in [
        PathBuf::from(r"\\?\C:\workspace"),
        PathBuf::from(r"\\.\C:\workspace"),
        PathBuf::from(r"\\server\share\workspace"),
        dir.path().join("file.txt:stream"),
        dir.path().join("missing./child"),
        dir.path().join("missing /child"),
        dir.path().join("CoN.txt"),
        dir.path().join("nUl"),
        dir.path().join("COM1.txt"),
        dir.path().join("LPT².txt"),
    ] {
        assert_eq!(
            policy.resolve(&path).unwrap_err().code,
            ErrorCode::PathOutsideWorkspace,
            "{path:?}"
        );
        assert_eq!(
            policy.add_root(&path).unwrap_err().code,
            ErrorCode::PathOutsideWorkspace,
            "{path:?}"
        );
    }
}
