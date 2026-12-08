//! Resolves the paths Chat finds in Agent text (`fileViewer/resolveReferences`).
//!
//! Authorization happens before this module: the caller passes the Task Workspace its client
//! may read. A reference is first checked as written. An absolute or `~/` path names any file
//! the App Server can read, as the File Viewer opens such paths on user activation (ADR-0033),
//! but a folder only inside the Task Workspace, where the file tree can reveal it. A relative
//! path stays inside the Task Workspace: parent components and symlinks leaving it name nothing.
//!
//! What names nothing as written is matched by the end of its path against one bounded listing
//! of the Task Workspace per request, shared by every such reference. The listing respects Git
//! and `.ignore` rules, skips symlinks, and stops after `SCAN` entries or `SCAN_TIME`, so a huge
//! or unrelated folder costs a bounded walk and leaves later names unmatched.
use openaide_app_server_protocol::file_references::{
    FileReferenceMatch, FileReferenceResolution, FileReferencesResult,
};
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

#[cfg(test)]
#[path = "file_references_tests.rs"]
mod tests;

/// Chat asks about the references of the messages it renders; this bounds one request.
const MAX_REFERENCES: usize = 100;
/// The most matches one answer carries; `total` still counts every match.
const MAX_MATCHES: usize = 20;
/// The listing's bounds, shared with `fileViewer/search`.
const SCAN: usize = 20_000;
const SCAN_TIME: Duration = Duration::from_secs(2);

/// What one request did, for its log record. It holds counts only, never paths.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ResolveStats {
    pub answered: usize,
    /// References that name a file or folder exactly as written.
    pub exact: usize,
    /// References found by the end of their path: one match, several, or none at all.
    pub single: usize,
    pub several: usize,
    pub none: usize,
    /// Entries the listing walked; `None` when every reference resolved as written.
    pub scanned: Option<usize>,
    /// The listing stopped at its entry or time limit, or skipped an unreadable entry.
    pub listing_truncated: bool,
}

/// Answers each reference with what it names, best first. `home` expands `~/`.
pub fn resolve(
    root: &Path,
    home: Option<&Path>,
    references: &[String],
) -> (FileReferencesResult, ResolveStats) {
    let mut stats = ResolveStats::default();
    let Ok(root) = fs::canonicalize(root) else {
        let result = FileReferencesResult {
            references: vec![],
            truncated: false,
            error: Some("unavailable".into()),
        };
        return (result, stats);
    };
    let all = references.len();
    let answered = &references[..all.min(MAX_REFERENCES)];
    stats.answered = answered.len();
    let mut found: Vec<Vec<Found>> = Vec::with_capacity(answered.len());
    // References still unresolved, keyed by their last path component, which a match shares.
    let mut pending: HashMap<String, Vec<Pending>> = HashMap::new();
    for (index, reference) in answered.iter().enumerate() {
        let as_written = match Target::parse(reference, home) {
            Target::Absolute {
                path,
                shown,
                folder,
            } => absolute(&root, &path, shown, folder),
            Target::Relative { path, folder } => {
                let exact = relative_exact(&root, &path, folder);
                if exact.is_none() {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    pending.entry(name).or_default().push(Pending {
                        index,
                        suffix: path,
                        folder,
                    });
                }
                exact
            }
            Target::Nothing => None,
        };
        if as_written.is_some() {
            stats.exact += 1;
        }
        found.push(as_written.into_iter().collect());
    }
    if !pending.is_empty() {
        let listing = list_matches(&root, &pending, &mut found);
        stats.scanned = Some(listing.scanned);
        stats.listing_truncated = listing.truncated;
        for unresolved in pending.values().flatten() {
            match found[unresolved.index].len() {
                0 => stats.none += 1,
                1 => stats.single += 1,
                _ => stats.several += 1,
            }
        }
    }
    let references = answered
        .iter()
        .zip(found)
        .map(|(reference, mut matches)| {
            // Newest first, as the file the Agent just worked on is the likeliest meaning;
            // `None` sorts last. Then the shorter path, then alphabetical, for a stable order.
            matches.sort_by(|a, b| {
                b.modified
                    .cmp(&a.modified)
                    .then(a.path.len().cmp(&b.path.len()))
                    .then_with(|| a.path.cmp(&b.path))
            });
            let total = matches.len() as u32;
            matches.truncate(MAX_MATCHES);
            FileReferenceResolution {
                reference: reference.clone(),
                total,
                matches: matches.into_iter().map(Found::into_match).collect(),
            }
        })
        .collect();
    let result = FileReferencesResult {
        truncated: answered.len() < all || stats.listing_truncated,
        references,
        error: None,
    };
    (result, stats)
}

/// The App Server user's home folder, which `~/` references name.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

enum Target {
    /// `shown` is the path to answer with: as written, or with `~` expanded.
    Absolute {
        path: PathBuf,
        shown: String,
        folder: bool,
    },
    /// Relative to the Task Workspace, with `/` separators and no leading `./`.
    Relative {
        path: String,
        folder: bool,
    },
    Nothing,
}

impl Target {
    /// A trailing separator asks for a folder only.
    fn parse(reference: &str, home: Option<&Path>) -> Self {
        let trimmed = reference.trim();
        let text = trimmed.trim_end_matches(['/', '\\']);
        let folder = text.len() < trimmed.len();
        if text.is_empty() {
            return Self::Nothing;
        }
        if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
            let Some(home) = home else {
                return Self::Nothing;
            };
            let path = home.join(rest);
            let shown = path.to_string_lossy().into_owned();
            return Self::Absolute {
                path,
                shown,
                folder,
            };
        }
        if Path::new(text).is_absolute() {
            return Self::Absolute {
                path: PathBuf::from(text),
                shown: text.to_string(),
                folder,
            };
        }
        let normalized = if cfg!(windows) {
            text.replace('\\', "/")
        } else {
            text.to_string()
        };
        let mut path = normalized.as_str();
        while let Some(rest) = path.strip_prefix("./") {
            path = rest;
        }
        // Only plain names: `..` or a drive prefix could leave the Task Workspace.
        let plain = Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if path.is_empty() || !plain {
            return Self::Nothing;
        }
        Self::Relative {
            path: path.to_string(),
            folder,
        }
    }
}

struct Pending {
    index: usize,
    suffix: String,
    folder: bool,
}

struct Found {
    path: String,
    directory: bool,
    modified: Option<u64>,
}

impl Found {
    fn into_match(self) -> FileReferenceMatch {
        FileReferenceMatch {
            path: self.path,
            directory: self.directory,
            modified_at_ms: self.modified,
        }
    }
}

fn absolute(root: &Path, path: &Path, shown: String, folder: bool) -> Option<Found> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.is_file() && !folder {
        return Some(Found {
            path: shown,
            directory: false,
            modified: modified_ms(&metadata),
        });
    }
    if !metadata.is_dir() {
        return None;
    }
    // The tree reveals folders inside the Task Workspace only; its root is already shown.
    let inside = relative(root, &fs::canonicalize(path).ok()?).filter(|path| !path.is_empty())?;
    Some(Found {
        path: inside,
        directory: true,
        modified: modified_ms(&metadata),
    })
}

fn relative_exact(root: &Path, path: &str, folder: bool) -> Option<Found> {
    let canonical = fs::canonicalize(root.join(path)).ok()?;
    if !canonical.starts_with(root) || canonical == root {
        return None;
    }
    let metadata = fs::metadata(&canonical).ok()?;
    let directory = metadata.is_dir();
    if !directory && (folder || !metadata.is_file()) {
        return None;
    }
    Some(Found {
        path: path.to_string(),
        directory,
        modified: modified_ms(&metadata),
    })
}

struct Listing {
    scanned: usize,
    truncated: bool,
}

/// Walks the Task Workspace once and adds every entry whose path ends with a pending reference.
fn list_matches(
    root: &Path,
    pending: &HashMap<String, Vec<Pending>>,
    found: &mut [Vec<Found>],
) -> Listing {
    let started = Instant::now();
    let mut listing = Listing {
        scanned: 0,
        truncated: false,
    };
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    for item in walker {
        if listing.scanned >= SCAN || started.elapsed() > SCAN_TIME {
            listing.truncated = true;
            break;
        }
        listing.scanned += 1;
        let Ok(item) = item else {
            listing.truncated = true;
            continue;
        };
        let Some(file_type) = item.file_type() else {
            continue;
        };
        // Symlinks are skipped, so a match never leads outside the Task Workspace.
        let directory = file_type.is_dir();
        if item.depth() == 0 || !(directory || file_type.is_file()) {
            continue;
        }
        let Some(candidates) = item.file_name().to_str().and_then(|name| pending.get(name)) else {
            continue;
        };
        let Some(path) = relative(root, item.path()) else {
            continue;
        };
        for candidate in candidates {
            if (candidate.folder && !directory) || !ends_with_path(&path, &candidate.suffix) {
                continue;
            }
            found[candidate.index].push(Found {
                path: path.clone(),
                directory,
                modified: item.metadata().ok().as_ref().and_then(modified_ms),
            });
        }
    }
    listing
}

/// Whether `path` ends with every component of `suffix`; equal paths resolved as written.
fn ends_with_path(path: &str, suffix: &str) -> bool {
    path.len() > suffix.len()
        && path.ends_with(suffix)
        && path.as_bytes()[path.len() - suffix.len() - 1] == b'/'
}

fn relative(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root)
        .ok()?
        .to_str()
        .map(|path| path.replace(std::path::MAIN_SEPARATOR, "/"))
}

fn modified_ms(metadata: &fs::Metadata) -> Option<u64> {
    let since_epoch = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(since_epoch.as_millis()).ok()
}
