use super::*;
use std::time::SystemTime;

fn write(root: &Path, path: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "x").unwrap();
}

/// Sets a file's modification time to `seconds` after the epoch, which orders the matches.
fn modified(root: &Path, path: &str, seconds: u64) {
    let file = fs::File::options()
        .write(true)
        .open(root.join(path))
        .unwrap();
    // timing: data — a timestamp value written to the file, never waited on.
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

fn references(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

/// The paths each reference resolved to, with the total, in request order.
fn answers(result: &FileReferencesResult) -> Vec<(Vec<&str>, u32)> {
    result
        .references
        .iter()
        .map(|answer| {
            let paths = answer.matches.iter().map(|m| m.path.as_str()).collect();
            (paths, answer.total)
        })
        .collect()
}

#[test]
fn a_path_as_written_wins_over_matches_elsewhere() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "AGENTS.md");
    write(root.path(), "packages/frontend/AGENTS.md");
    write(root.path(), "docs/web.md");
    let (result, stats) = resolve(
        root.path(),
        None,
        &references(&["AGENTS.md", "./docs/web.md", "docs", "docs/"]),
    );
    assert_eq!(
        answers(&result),
        vec![
            (vec!["AGENTS.md"], 1),
            (vec!["docs/web.md"], 1),
            (vec!["docs"], 1),
            (vec!["docs"], 1),
        ]
    );
    assert!(result.references[2].matches[0].directory);
    assert_eq!(
        (stats.exact, stats.scanned),
        (4, None),
        "no listing was needed"
    );
}

#[test]
fn a_name_or_path_end_finds_the_file_under_a_subfolder() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "packages/frontend/src/components/Composer.tsx");
    write(root.path(), "openaide-rs/src/storage/task_journal/model.rs");
    write(root.path(), "packages/frontend/prototypes/start/index.html");
    let (result, stats) = resolve(
        root.path(),
        None,
        &references(&[
            "Composer.tsx",
            "task_journal/model.rs",
            "prototypes/",
            "poser.tsx",
            "journal/model.rs",
        ]),
    );
    assert_eq!(
        answers(&result),
        vec![
            (vec!["packages/frontend/src/components/Composer.tsx"], 1),
            (vec!["openaide-rs/src/storage/task_journal/model.rs"], 1),
            (vec!["packages/frontend/prototypes"], 1),
            (vec![], 0),
            (vec![], 0),
        ],
        "a match ends at a whole path component"
    );
    assert!(result.references[2].matches[0].directory);
    assert_eq!((stats.single, stats.none), (3, 2));
    assert!(!result.truncated);
}

#[test]
fn several_matches_come_newest_first_then_shorter_then_alphabetical() {
    let root = tempfile::tempdir().unwrap();
    for path in [
        "site/docs/index.html",
        "site/blog/index.html",
        "a/index.html",
        "b/index.html",
        "site/new/old/index.html",
    ] {
        write(root.path(), path);
        modified(root.path(), path, 1_000);
    }
    modified(root.path(), "site/new/old/index.html", 2_000);
    let (result, stats) = resolve(root.path(), None, &references(&["index.html"]));
    assert_eq!(
        answers(&result),
        vec![(
            vec![
                "site/new/old/index.html",
                "a/index.html",
                "b/index.html",
                "site/blog/index.html",
                "site/docs/index.html",
            ],
            5
        )]
    );
    assert_eq!(
        result.references[0].matches[0].modified_at_ms,
        Some(2_000_000)
    );
    assert_eq!(stats.several, 1);
}

#[test]
fn an_answer_carries_twenty_matches_and_counts_the_rest() {
    let root = tempfile::tempdir().unwrap();
    for service in 0..25 {
        write(root.path(), &format!("services/s{service:02}/.env"));
    }
    let (result, _) = resolve(root.path(), None, &references(&[".env"]));
    assert_eq!(result.references[0].matches.len(), 20);
    assert_eq!(result.references[0].total, 25);
}

#[test]
fn the_listing_skips_ignored_files_but_a_path_as_written_still_names_one() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(".ignore"), "node_modules/\n").unwrap();
    write(root.path(), "node_modules/react/index.js");
    let (result, _) = resolve(
        root.path(),
        None,
        &references(&["react/index.js", "node_modules/react/index.js"]),
    );
    assert_eq!(
        answers(&result),
        vec![(vec![], 0), (vec!["node_modules/react/index.js"], 1)]
    );
}

#[test]
fn absolute_and_home_paths_name_only_what_exists() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".ssh/known_hosts");
    write(root.path(), "docs/web.md");
    let outside = home.path().join(".ssh/known_hosts");
    let outside_folder = home.path().join(".ssh");
    let inside_folder = root.path().join("docs");
    let (result, stats) = resolve(
        root.path(),
        Some(home.path()),
        &[
            "~/.ssh/known_hosts".to_string(),
            outside.to_string_lossy().into_owned(),
            "/api/me".to_string(),
            outside_folder.to_string_lossy().into_owned(),
            format!("{}/", inside_folder.to_string_lossy()),
            root.path().to_string_lossy().into_owned(),
        ],
    );
    let outside = outside.to_string_lossy();
    assert_eq!(
        answers(&result),
        vec![
            (vec![outside.as_ref()], 1),
            (vec![outside.as_ref()], 1),
            (vec![], 0),
            (vec![], 0),
            (vec!["docs"], 1),
            (vec![], 0),
        ],
        "a folder opens only inside the Task Workspace, below its root"
    );
    assert_eq!((stats.exact, stats.scanned), (3, None));
    let (without_home, _) = resolve(root.path(), None, &references(&["~/.ssh/known_hosts"]));
    assert_eq!(answers(&without_home), vec![(vec![], 0)]);
}

#[test]
fn relative_references_never_leave_the_task_workspace() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("workspace");
    fs::create_dir(&root).unwrap();
    write(parent.path(), "secret.txt");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(parent.path().join("secret.txt"), root.join("escape.txt"))
            .unwrap();
        std::os::unix::fs::symlink(parent.path(), root.join("up")).unwrap();
    }
    let (result, _) = resolve(
        &root,
        None,
        &references(&["../secret.txt", "escape.txt", "secret.txt", "up/secret.txt"]),
    );
    assert_eq!(
        answers(&result),
        vec![(vec![], 0), (vec![], 0), (vec![], 0), (vec![], 0)]
    );
}

#[test]
fn a_request_answers_a_bounded_number_of_references() {
    let root = tempfile::tempdir().unwrap();
    let many: Vec<String> = (0..101)
        .map(|index| format!("missing-{index}.ts"))
        .collect();
    let (result, stats) = resolve(root.path(), None, &many);
    assert_eq!(result.references.len(), 100);
    assert_eq!(stats.answered, 100);
    assert!(result.truncated);
}

#[test]
fn an_unavailable_workspace_is_a_classified_error() {
    let parent = tempfile::tempdir().unwrap();
    let (result, _) = resolve(&parent.path().join("gone"), None, &references(&["a.ts"]));
    assert_eq!(result.error.as_deref(), Some("unavailable"));
    assert!(result.references.is_empty());
}
