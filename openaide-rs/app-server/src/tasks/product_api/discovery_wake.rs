//! Only explicit refresh and the first Tasks subscription may start a recently used Agent.
//! Catalog observations must never count as use, or discovery would renew itself forever.
use super::{NativeCatalogRefreshRequester, TaskProductApi};
use crate::storage::records::{TaskLifecycle, TaskRecord};
use crate::time::activity_millis;
use std::collections::HashSet;
use std::time::Instant;

const RECENT_MS: i128 = 7 * 24 * 60 * 60 * 1000;
const STARTUP_COOLDOWN_MS: i128 = 5 * 60 * 1000;

impl TaskProductApi {
    pub(super) fn discovery_wake_set(
        &self,
        requester: Option<NativeCatalogRefreshRequester>,
        tasks: &[TaskRecord],
        refresh_id: &str,
    ) -> HashSet<String> {
        let startup = match requester {
            Some(NativeCatalogRefreshRequester::ClientRefresh) => false,
            Some(NativeCatalogRefreshRequester::NavigationSubscribed)
                if self.native_catalog_refresh.first_subscription() =>
            {
                true
            }
            _ => return HashSet::new(),
        };
        let started = Instant::now();
        let now = activity_millis(&crate::time::now_string()).unwrap_or_default();
        let path = self.store.root().join("discovery-startup.ms");
        crate::logging::info(
            "discovery_wake_check_started",
            serde_json::json!({
                "operation":"agent/discovery_wake","operation_id":refresh_id,"attempt":1,"startup":startup
            }),
        );
        let mut eligible = HashSet::new();
        let mut errors = 0;
        let mut cooldown = false;
        if startup {
            match std::fs::read_to_string(&path) {
                Ok(value) => match value.trim().parse::<i128>() {
                    Ok(last) => {
                        cooldown = (0..STARTUP_COOLDOWN_MS).contains(&now.saturating_sub(last))
                    }
                    Err(_) => errors += 1,
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => errors += 1,
            }
        }
        if !cooldown {
            for task in tasks {
                if task.tombstoned
                    || matches!(task.lifecycle, TaskLifecycle::Prepared { .. })
                    || eligible.contains(&task.agent_id)
                {
                    continue;
                }
                // Use local actions, not last_activity (also advanced by external listings).
                let recent = |time: i128| (0..RECENT_MS).contains(&now.saturating_sub(time));
                let used = task
                    .composer_history
                    .entries()
                    .first()
                    .and_then(|e| activity_millis(&e.accepted_at))
                    .is_some_and(recent)
                    || activity_millis(&task.created_at).is_some_and(recent)
                    || match self
                        .store
                        .task_journal()
                        .task_last_used_millis(&task.task_id)
                    {
                        Ok(marker) => marker.is_some_and(recent),
                        Err(_) => {
                            errors += 1;
                            false
                        }
                    };
                if used {
                    eligible.insert(task.agent_id.clone());
                }
            }
            if startup
                && !eligible.is_empty()
                && crate::storage::atomic::write_bytes(&path, now.to_string().as_bytes()).is_err()
            {
                errors += 1;
            }
        }
        let fields = serde_json::json!({
            "operation":"agent/discovery_wake","operation_id":refresh_id,"attempt":1,
            "outcome":if errors>0 {"partial"} else if cooldown {"cooldown"} else {"completed"},
            "eligible_agents":eligible.len(), "marker_errors":errors,"duration_ms":started.elapsed().as_millis(),
            "error_kind":(errors>0).then_some("usage_marker")
        });
        if errors > 0 {
            crate::logging::warn("discovery_wake_check_completed", fields);
        } else {
            crate::logging::info("discovery_wake_check_completed", fields);
        }
        eligible
    }
}
