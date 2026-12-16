//! Install lock protects pruning. A lease outlives publication and protects every live process.
use super::*;
pub(super) fn prune_old_versions(runtimes_root: &Path, current: &str) {
    let Ok(entries) = fs::read_dir(runtimes_root) else {
        return;
    };
    let mut versions = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (entry.path().is_dir() && name != current)
                .then(|| {
                    version_key(&name, installed_at(&entry.path())).map(|key| (key, entry.path()))
                })
                .flatten()
        })
        .collect::<Vec<_>>();
    versions.sort_by(|left, right| right.0.cmp(&left.0));

    for (_, version_root) in versions.into_iter().skip(1) {
        prune_unleased_version(&version_root);
    }
}

/// When an installation was published; orders installations of one adapter
/// version built from different fork commits (`<version>-<commit>`), whose names
/// carry no order. Unmarked directories sort first, so they are pruned first.
fn installed_at(version_root: &Path) -> std::time::SystemTime {
    fs::metadata(version_root.join(MANAGED_MARKER))
        .and_then(|metadata| metadata.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}

type VersionKey = (u64, u64, u64, std::time::SystemTime, String);

fn version_key(version: &str, installed_at: std::time::SystemTime) -> Option<VersionKey> {
    let numeric = version
        .split_once('-')
        .map_or(version, |(numeric, _)| numeric);
    let mut parts = numeric.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    parts
        .next()
        .is_none()
        .then(|| (major, minor, patch, installed_at, version.to_string()))
}

pub(super) fn prune_unleased_version(version_root: &Path) {
    let Ok(lease) = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(version_root.join(".lease"))
    else {
        return;
    };
    if lease.try_lock_exclusive().is_ok() {
        // Windows requires the file to be closed. The install lock still
        // prevents new launches from acquiring a lease until deletion ends.
        drop(lease);
        let _ = fs::remove_dir_all(version_root);
    }
}
