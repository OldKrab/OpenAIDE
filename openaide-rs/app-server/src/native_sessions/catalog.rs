use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::dispatcher::Dispatcher;
use crate::navigation::{NavigationChange, SessionRow};
use crate::protocol::errors::RuntimeError;
use crate::storage::{atomic, Store};

const CATALOG_VERSION: u32 = 4;

/// Stable Agent-scoped identity for one Agent-owned conversation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSessionRef {
    pub(crate) agent_id: String,
    pub(crate) session_id: String,
}

impl NativeSessionRef {
    pub(crate) fn new(agent_id: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            agent_id: agent_id.into(),
            session_id: session_id.into(),
        }
    }
}

/// Metadata observed through `session/list`; absence never clears a known value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSessionObservation {
    pub(crate) reference: NativeSessionRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_activity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSessionCatalogEntry {
    pub(crate) project_id: String,
    pub(crate) workspace_root: String,
    #[serde(flatten)]
    pub(crate) observation: NativeSessionObservation,
    /// Client-owned display fallback for lifecycle responses that carry no Agent title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) local_fallback_title: Option<String>,
    /// OpenAIDE-owned presentation metadata is independent of Agent discovery updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) user_title: Option<String>,
    #[serde(default)]
    pub(crate) pinned: bool,
}

/// Durable Native Session listing observations. ACP cursors and refresh generations stay in memory.
///
/// Navigation shows these sessions from its own memory, so every change made here ends with
/// [`NativeSessionCatalog::announce`], under the catalog lock.
#[derive(Clone)]
pub(crate) struct NativeSessionCatalog {
    store: Store,
    state: Arc<Mutex<StoredNativeSessionCatalog>>,
    dispatcher: Dispatcher,
    discovery: super::discovery_state::DiscoveryState,
}

impl NativeSessionCatalog {
    #[cfg(test)]
    pub(crate) fn open(store: Store) -> Result<Self, RuntimeError> {
        Self::open_for(store, Dispatcher::new())
    }

    /// Reads the catalog and tells Navigation everything it holds.
    pub(crate) fn open_for(store: Store, dispatcher: Dispatcher) -> Result<Self, RuntimeError> {
        let path = catalog_path(&store);
        let state = if path.exists() {
            let text = std::fs::read_to_string(path)?;
            serde_json::from_str(&text)?
        } else {
            StoredNativeSessionCatalog::default()
        };
        dispatcher.navigation_changed(NavigationChange::Sessions {
            changed: state
                .entries
                .iter()
                .map(|entry| state.session_row(entry))
                .collect(),
            removed: Vec::new(),
        });
        Ok(Self {
            store,
            state: Arc::new(Mutex::new(state)),
            discovery: super::discovery_state::DiscoveryState::new(dispatcher.clone()),
            dispatcher,
        })
    }

    /// Tells Navigation what these sessions are now. Runs under the catalog lock, so changes to
    /// one session arrive in the order they were made.
    fn announce<'a>(
        &self,
        state: &StoredNativeSessionCatalog,
        references: impl IntoIterator<Item = &'a NativeSessionRef>,
    ) {
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        for reference in references {
            match state.entry(reference) {
                Some(entry) => changed.push(state.session_row(entry)),
                None => removed.push(reference.clone()),
            }
        }
        if !changed.is_empty() || !removed.is_empty() {
            self.dispatcher
                .navigation_changed(NavigationChange::Sessions { changed, removed });
        }
    }

    /// Discovery progress and demand, shared with every clone of the catalog.
    pub(crate) fn discovery(&self) -> &super::discovery_state::DiscoveryState {
        &self.discovery
    }

    /// Commits one successful page without interpreting omitted sessions as deletion.
    #[cfg(test)]
    pub(crate) fn record_page(
        &self,
        project_id: &str,
        workspace_root: &str,
        observations: Vec<NativeSessionObservation>,
    ) -> Result<(), RuntimeError> {
        self.record_page_from_scan(project_id, workspace_root, observations, None)
    }

    /// An in-flight page cannot overwrite newer evidence or resurrect a removed identity.
    pub(crate) fn record_page_from_scan(
        &self,
        project_id: &str,
        workspace_root: &str,
        observations: Vec<NativeSessionObservation>,
        scan_generation: Option<u64>,
    ) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        let mut changed = Vec::new();
        for observation in observations {
            if scan_generation
                .is_some_and(|generation| state.newer_than(&observation.reference, generation))
            {
                continue;
            }
            state.observe(&observation.reference);
            if let Some(existing) = state
                .entries
                .iter_mut()
                .find(|entry| entry.observation.reference == observation.reference)
            {
                if existing.workspace_root != workspace_root {
                    crate::logging::warn(
                        "native_session_catalog_workspace_conflict",
                        serde_json::json!({
                            "agent_id": observation.reference.agent_id,
                            "session_id": observation.reference.session_id,
                        }),
                    );
                    continue;
                }
                // Project ownership can become more specific when a parent or
                // child Project is added after this session was first observed.
                let mut entry_changed = existing.project_id != project_id;
                if entry_changed {
                    existing.project_id = project_id.to_string();
                }
                let advances_activity = observation
                    .last_activity
                    .as_deref()
                    .and_then(crate::time::activity_millis)
                    .zip(
                        existing
                            .observation
                            .last_activity
                            .as_deref()
                            .and_then(crate::time::activity_millis),
                    )
                    .is_some_and(|(incoming, current)| incoming > current)
                    || (observation.last_activity.is_some()
                        && existing.observation.last_activity.is_none());
                // A listing page may lag behind a live session_info_update. Only newer
                // activity evidence may replace metadata already held by the catalog.
                if advances_activity {
                    existing.observation.last_activity = observation.last_activity;
                    if observation.title.is_some() {
                        existing.observation.title = observation.title;
                    }
                    entry_changed = true;
                } else if existing.observation.title.is_none() && observation.title.is_some() {
                    existing.observation.title = observation.title;
                    entry_changed = true;
                }
                if entry_changed {
                    changed.push(observation.reference);
                }
                continue;
            }
            changed.push(observation.reference.clone());
            state.entries.push(NativeSessionCatalogEntry {
                project_id: project_id.to_string(),
                workspace_root: workspace_root.to_string(),
                observation,
                local_fallback_title: None,
                user_title: None,
                pinned: false,
            });
        }
        // A refresh re-lists sessions that rarely change, and this write holds the catalog
        // lock across a whole-file fsync that other catalog users would queue behind.
        if !changed.is_empty() {
            let written = atomic::write_json(&catalog_path(&self.store), &*state);
            // The memory already changed, whether or not the write succeeded.
            self.announce(&state, &changed);
            written?;
        }
        Ok(())
    }

    /// Persists the authoritative identity returned by `session/fork` without
    /// pretending the local fallback is Agent-owned session metadata.
    pub(crate) fn record_fork(
        &self,
        project_id: &str,
        workspace_root: &str,
        reference: NativeSessionRef,
        local_fallback_title: String,
    ) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        state.observe(&reference);
        if state
            .entries
            .iter()
            .any(|entry| entry.observation.reference == reference)
        {
            return Ok(());
        }
        // Persist the candidate before publishing it in memory. A failed write
        // must not make live navigation disagree with the restart baseline.
        let mut candidate = state.clone();
        candidate.entries.push(NativeSessionCatalogEntry {
            project_id: project_id.to_string(),
            workspace_root: workspace_root.to_string(),
            observation: NativeSessionObservation {
                reference: reference.clone(),
                title: None,
                last_activity: Some(crate::time::now_string()),
            },
            local_fallback_title: Some(local_fallback_title),
            user_title: None,
            pinned: false,
        });
        candidate.version = CATALOG_VERSION;
        atomic::write_json(&catalog_path(&self.store), &candidate)?;
        *state = candidate;
        self.announce(&state, [&reference]);
        Ok(())
    }

    /// Merges authoritative metadata observed from an already-live Native Session.
    /// `title` distinguishes an omitted field from an explicit clear.
    pub(crate) fn record_live_metadata(
        &self,
        reference: &NativeSessionRef,
        title: Option<Option<String>>,
        updated_at: Option<String>,
    ) -> Result<bool, RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        state.observe(reference);
        let Some(existing) = state
            .entries
            .iter_mut()
            .find(|entry| &entry.observation.reference == reference)
        else {
            return Ok(false);
        };
        let mut changed = false;
        if let Some(title) = title {
            if existing.observation.title != title {
                existing.observation.title = title;
                changed = true;
            }
        }
        if let Some(updated_at) = updated_at {
            let advances_activity = crate::time::activity_millis(&updated_at)
                .zip(
                    existing
                        .observation
                        .last_activity
                        .as_deref()
                        .and_then(crate::time::activity_millis),
                )
                .is_some_and(|(incoming, current)| incoming > current)
                || existing.observation.last_activity.is_none();
            if advances_activity {
                existing.observation.last_activity = Some(updated_at);
                changed = true;
            }
        }
        if changed {
            let written = atomic::write_json(&catalog_path(&self.store), &*state);
            // The memory already changed, whether or not the write succeeded.
            self.announce(&state, [reference]);
            written?;
        }
        Ok(changed)
    }

    #[cfg(test)]
    pub(crate) fn project(&self, project_id: &str) -> Vec<NativeSessionObservation> {
        self.project_entries(project_id)
            .into_iter()
            .map(|entry| entry.observation)
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn project_entries(&self, project_id: &str) -> Vec<NativeSessionCatalogEntry> {
        self.state
            .lock()
            .expect("native session catalog poisoned")
            .entries
            .iter()
            .filter(|entry| entry.project_id == project_id)
            .cloned()
            .collect()
    }

    pub(crate) fn entries(&self) -> Vec<NativeSessionCatalogEntry> {
        self.state
            .lock()
            .expect("native session catalog poisoned")
            .entries
            .clone()
    }

    pub(crate) fn entry(&self, reference: &NativeSessionRef) -> Option<NativeSessionCatalogEntry> {
        self.state
            .lock()
            .expect("native session catalog poisoned")
            .entries
            .iter()
            .find(|entry| &entry.observation.reference == reference)
            .cloned()
    }

    /// Returns whether OpenAIDE locally hides this Agent-owned session.
    pub(crate) fn is_archived(&self, reference: &NativeSessionRef) -> bool {
        self.state
            .lock()
            .expect("native session catalog poisoned")
            .archived
            .contains(reference)
    }

    /// Durably hides a catalog entry without mutating the Agent-owned session.
    pub(crate) fn archive(&self, reference: &NativeSessionRef) -> Result<bool, RuntimeError> {
        self.set_archived(reference, true)
    }

    /// Durably archives one cleanup selection with a single catalog commit.
    /// Results align with `references`; `false` means discovery no longer owns that identity.
    pub(crate) fn archive_many(
        &self,
        references: &[NativeSessionRef],
    ) -> Result<Vec<bool>, RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        for reference in references {
            state.observe(reference);
        }
        let known_references = state
            .entries
            .iter()
            .map(|entry| entry.observation.reference.clone())
            .collect::<std::collections::HashSet<_>>();
        let results = references
            .iter()
            .map(|reference| known_references.contains(reference))
            .collect::<Vec<_>>();
        if !references
            .iter()
            .zip(results.iter())
            .any(|(reference, known)| *known && !state.archived.contains(reference))
        {
            return Ok(results);
        }

        // Persist the complete selection before replacing memory. Navigation must
        // never expose a partly archived batch or state that restart cannot recover.
        let mut candidate = state.clone();
        candidate.version = CATALOG_VERSION;
        for (reference, known) in references.iter().zip(results.iter()) {
            if !known {
                continue;
            }
            candidate.archived.insert(reference.clone());
            if let Some(entry) = candidate
                .entries
                .iter_mut()
                .find(|entry| &entry.observation.reference == reference)
            {
                entry.pinned = false;
            }
        }
        atomic::write_json(&catalog_path(&self.store), &candidate)?;
        *state = candidate;
        self.announce(&state, references);
        Ok(results)
    }

    /// Records cleanup intent even when discovery has not observed the Agent identity yet.
    pub(crate) fn archive_task_identity(
        &self,
        reference: &NativeSessionRef,
    ) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        state.observe(reference);
        if state.archived.contains(reference) {
            return Ok(());
        }
        let mut candidate = state.clone();
        candidate.version = CATALOG_VERSION;
        candidate.archived.insert(reference.clone());
        atomic::write_json(&catalog_path(&self.store), &candidate)?;
        *state = candidate;
        self.announce(&state, [reference]);
        Ok(())
    }

    /// Durably returns a catalog entry to active discovery without loading it.
    pub(crate) fn restore(&self, reference: &NativeSessionRef) -> Result<bool, RuntimeError> {
        self.set_archived(reference, false)
    }

    /// Persists OpenAIDE-owned presentation metadata without mutating the Agent session.
    pub(crate) fn set_metadata(
        &self,
        reference: &NativeSessionRef,
        user_title: Option<String>,
        pinned: Option<bool>,
    ) -> Result<bool, RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        state.observe(reference);
        let Some(index) = state
            .entries
            .iter()
            .position(|entry| &entry.observation.reference == reference)
        else {
            return Ok(false);
        };
        let mut candidate = state.clone();
        candidate.version = CATALOG_VERSION;
        if let Some(user_title) = user_title {
            candidate.entries[index].user_title = Some(user_title);
        }
        if let Some(pinned) = pinned {
            candidate.entries[index].pinned = pinned;
        }
        atomic::write_json(&catalog_path(&self.store), &candidate)?;
        *state = candidate;
        self.announce(&state, [reference]);
        Ok(true)
    }

    fn set_archived(
        &self,
        reference: &NativeSessionRef,
        archived: bool,
    ) -> Result<bool, RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        state.observe(reference);
        if !state
            .entries
            .iter()
            .any(|entry| &entry.observation.reference == reference)
        {
            return Ok(false);
        }
        let already_matches = state.archived.contains(reference) == archived;
        if already_matches {
            return Ok(true);
        }
        // Persist the candidate before replacing memory so a failed atomic write
        // cannot make live subscriptions disagree with the restart baseline.
        let mut candidate = state.clone();
        candidate.version = CATALOG_VERSION;
        if archived {
            candidate.archived.insert(reference.clone());
            if let Some(entry) = candidate
                .entries
                .iter_mut()
                .find(|entry| &entry.observation.reference == reference)
            {
                entry.pinned = false;
            }
        } else {
            candidate.archived.remove(reference);
        }
        atomic::write_json(&catalog_path(&self.store), &candidate)?;
        *state = candidate;
        self.announce(&state, [reference]);
        Ok(true)
    }

    pub(crate) fn observation_generation(&self) -> u64 {
        self.state
            .lock()
            .expect("native session catalog poisoned")
            .generation
    }

    /// Removes only after Agent success or authoritative missing-session evidence.
    pub(crate) fn remove(&self, reference: &NativeSessionRef) -> Result<bool, RuntimeError> {
        let existed = self.entry(reference).is_some();
        self.remove_if_unobserved(reference, None)?;
        Ok(existed)
    }

    /// Returns false when newer evidence invalidates the caller's absence observation.
    /// A missing catalog row remains eligible: adopted Tasks need not have a listing row.
    pub(crate) fn remove_if_unobserved(
        &self,
        reference: &NativeSessionRef,
        generation: Option<u64>,
    ) -> Result<bool, RuntimeError> {
        let mut state = self.state.lock().expect("native session catalog poisoned");
        if generation.is_some_and(|generation| state.newer_than(reference, generation)) {
            return Ok(false);
        }
        let mut candidate = state.clone();
        candidate.observe(reference);
        candidate
            .entries
            .retain(|entry| &entry.observation.reference != reference);
        candidate.archived.remove(reference);
        candidate.version = CATALOG_VERSION;
        atomic::write_json(&catalog_path(&self.store), &candidate)?;
        *state = candidate;
        self.announce(&state, [reference]);
        Ok(true)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoredNativeSessionCatalog {
    // Process-local ordering fences, including removed identities, expire on restart.
    // They are not a deletion ledger and never prevent a later fresh observation.
    #[serde(skip)]
    generation: u64,
    #[serde(skip)]
    observed: std::collections::HashMap<NativeSessionRef, u64>,
    version: u32,
    entries: Vec<NativeSessionCatalogEntry>,
    #[serde(default, skip_serializing_if = "std::collections::HashSet::is_empty")]
    archived: std::collections::HashSet<NativeSessionRef>,
}

impl Default for StoredNativeSessionCatalog {
    fn default() -> Self {
        Self {
            generation: 0,
            observed: Default::default(),
            version: CATALOG_VERSION,
            entries: Vec::new(),
            archived: std::collections::HashSet::new(),
        }
    }
}

fn catalog_path(store: &Store) -> std::path::PathBuf {
    store.root().join("native-sessions").join("catalog.json")
}

impl StoredNativeSessionCatalog {
    fn entry(&self, reference: &NativeSessionRef) -> Option<&NativeSessionCatalogEntry> {
        self.entries
            .iter()
            .find(|entry| &entry.observation.reference == reference)
    }

    fn session_row(&self, entry: &NativeSessionCatalogEntry) -> SessionRow {
        SessionRow {
            archived: self.archived.contains(&entry.observation.reference),
            entry: entry.clone(),
        }
    }

    fn observe(&mut self, reference: &NativeSessionRef) {
        self.generation += 1;
        self.observed.insert(reference.clone(), self.generation);
    }

    fn newer_than(&self, reference: &NativeSessionRef, generation: u64) -> bool {
        self.observed
            .get(reference)
            .is_some_and(|observed| *observed > generation)
    }
}
