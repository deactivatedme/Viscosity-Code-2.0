use super::*;
use std::{fs, sync::mpsc, time::Duration};
use tempfile::TempDir;
use vc_protocol::SearchReplaceParams;

fn root() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = vc_platform::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn params(root: &Path, query: &str) -> SearchStartParams {
    SearchStartParams {
        root: root.to_string_lossy().into_owned(),
        query: query.into(),
        is_regex: false,
        case_sensitive: true,
        whole_word: false,
        include: vec![],
        exclude: vec![],
        use_ignore_files: true,
        max_results: None,
        max_file_size: None,
    }
}

fn run(root: &Path, params: SearchStartParams) -> (Vec<SearchMatches>, SearchDone) {
    let (tx, rx) = mpsc::channel();
    let service = SearchService::default();
    let id = service
        .start(root.into(), params, move |event| tx.send(event).unwrap())
        .unwrap()
        .search_id;
    let mut files = Vec::new();
    while let Ok(event) = rx.recv_timeout(Duration::from_secs(5)) {
        match event {
            Event::Matches(matches) => {
                assert_eq!(matches.search_id, id);
                files.push(matches);
            }
            Event::Done(done) => {
                assert_eq!(done.search_id, id);
                assert_eq!(rx.try_iter().count(), 0);
                return (files, done);
            }
        }
    }
    panic!("search completion did not arrive");
}

#[test]
fn literals_regex_case_and_whole_word() {
    let (_dir, root) = root();
    fs::write(root.join("data"), "foo1 foo22 Foo1 foo1x\nfoo.\n").unwrap();
    let mut request = params(&root, "foo.");
    assert_eq!(run(&root, request.clone()).1.match_count, 1);
    request.query = r"foo\d+".into();
    request.is_regex = true;
    assert_eq!(run(&root, request.clone()).1.match_count, 3);
    request.whole_word = true;
    assert_eq!(run(&root, request.clone()).1.match_count, 2);
    request.case_sensitive = false;
    assert_eq!(run(&root, request).1.match_count, 3);
}

#[test]
fn globs_hidden_ignore_git_and_file_size_filters() {
    let (_dir, root) = root();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join(".git/ignored.ts"), "word").unwrap();
    fs::write(root.join(".gitignore"), "*.skip.ts\n").unwrap();
    for name in [
        "root.ts",
        ".dot.ts",
        "src/mid.ts",
        "src/ignored.skip.ts",
        "src/no.md",
        "src/cut.ts",
    ] {
        fs::write(root.join(name), "word").unwrap();
    }
    fs::write(root.join("binary.ts"), b"word\x00end").unwrap();
    fs::write(root.join("large.ts"), "word".repeat(20)).unwrap();
    let mut request = params(&root, "word");
    request.include = vec!["*.ts".into()];
    request.exclude = vec!["src/cut.ts".into()];
    request.max_file_size = Some(10);
    let (matches, done) = run(&root, request.clone());
    assert_eq!(done.files_searched, 3);
    assert_eq!(done.skipped_binary, 1);
    assert_eq!(done.skipped_too_large, 1);
    assert_eq!(
        matches
            .into_iter()
            .map(|file| file.relative_path)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["root.ts".to_string(), ".dot.ts".into(), "src/mid.ts".into()])
    );
    request.use_ignore_files = false;
    let (matches, done) = run(&root, request);
    assert_eq!(done.files_searched, 4);
    assert!(
        matches
            .iter()
            .any(|file| file.relative_path == "src/ignored.skip.ts")
    );
    assert!(
        !matches
            .iter()
            .any(|file| file.relative_path.starts_with(".git/"))
    );
}

#[test]
fn utf16_columns_preview_trimming_and_result_cap() {
    let (_dir, root) = root();
    let content = format!(
        "   é😀 hit\r\n{}hit{}\r\nhit\r\n",
        "a".repeat(360),
        "😀".repeat(200)
    );
    let mut bytes = vec![0xff, 0xfe];
    for unit in content.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    fs::write(root.join("text"), bytes).unwrap();
    let mut request = params(&root, "hit");
    request.max_results = Some(2);
    let (files, done) = run(&root, request);
    assert!(done.truncated);
    assert_eq!(done.match_count, 2);
    let first = &files[0].matches[0];
    assert_eq!(
        (first.line, first.start_column, first.end_column),
        (1, 8, 11)
    );
    assert_eq!(first.preview, "é😀 hit");
    assert_eq!((first.preview_match_start, first.preview_match_end), (4, 7));
    let second = &files[0].matches[1];
    let units = second.preview.encode_utf16().collect::<Vec<_>>();
    assert!(units.len() <= 300);
    assert_eq!(
        String::from_utf16(
            &units[second.preview_match_start as usize..second.preview_match_end as usize]
        )
        .unwrap(),
        "hit"
    );
}

#[test]
fn invalid_query_and_explicit_cancel() {
    let (_dir, root) = root();
    for (query, regex, expected) in [
        ("", false, "Enter a search query"),
        ("a\nb", false, "Multi-line search"),
        ("(", true, "unclosed"),
    ] {
        let mut request = params(&root, query);
        request.is_regex = regex;
        let error = SearchService::default()
            .start(root.clone(), request, |_| {})
            .err()
            .unwrap();
        assert_eq!(error.code, ErrorCode::InvalidParams);
        assert!(error.message.contains(expected));
    }
    fs::write(root.join("needle"), "needle").unwrap();
    let service = SearchService::default();
    let (reached, event) = mpsc::channel();
    let (release, pause) = mpsc::channel();
    let pause = Mutex::new(pause);
    let id = service
        .start(root.clone(), params(&root, "needle"), move |value| {
            if matches!(value, Event::Matches(_)) {
                reached.send(false).unwrap();
                state(&pause).recv_timeout(Duration::from_secs(5)).unwrap();
            } else if let Event::Done(done) = value {
                reached.send(done.cancelled).unwrap();
            }
        })
        .unwrap();
    assert!(!event.recv_timeout(Duration::from_secs(5)).unwrap());
    service.cancel(&id.search_id).unwrap();
    release.send(()).unwrap();
    assert!(event.recv_timeout(Duration::from_secs(5)).unwrap());
    assert_eq!(
        service.cancel(&id.search_id).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
fn replace_literal_and_capture_preserves_utf16_bom_and_crlf() {
    let (_dir, root) = root();
    let file = root.join("text");
    let mut bytes = vec![0xff, 0xfe];
    for unit in "abc 12\r\nabc 34\r\n".encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    fs::write(&file, bytes).unwrap();
    let mut request = SearchReplaceParams {
        root: root.to_string_lossy().into_owned(),
        query: "abc".into(),
        is_regex: false,
        case_sensitive: true,
        whole_word: false,
        replacement: "$1".into(),
        paths: vec!["text".into(), "missing".into()],
    };
    let replaced = replace(&root, request.clone()).unwrap();
    assert_eq!(replaced.total_replacements, 2);
    assert_eq!(
        replaced.results[1].error.as_ref().unwrap().code,
        ErrorCode::NotFound
    );
    request.is_regex = true;
    request.query = r"(\d+)".into();
    request.replacement = "[$1]".into();
    assert_eq!(replace(&root, request).unwrap().total_replacements, 4);
    let bytes = fs::read(file).unwrap();
    assert!(bytes.starts_with(&[0xff, 0xfe]));
    let decoded = String::from_utf16(
        &bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    // The second regex sees both occurrences of the literal '$1' as well as 12/34.
    assert_eq!(decoded, "$[1] [12]\r\n$[1] [34]\r\n");
}

#[test]
fn list_retains_the_first_sorted_paths_when_truncated() {
    let (_dir, root) = root();
    fs::create_dir(root.join("z")).unwrap();
    for file in ["z/file", "b", "a"] {
        fs::write(root.join(file), "").unwrap();
    }
    let request = SearchListParams {
        root: root.to_string_lossy().into_owned(),
        max_files: Some(2),
        exclude: None,
        use_ignore_files: None,
    };
    let list = list_files(&root, request).unwrap();
    assert_eq!(list.files, ["a", "b"]);
    assert!(list.truncated);
}
