use super::*;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

fn switch_phase_percent(phase: &str, done: u64, total: Option<u64>) -> Option<u8> {
    let (start, span) = match phase {
        "switch-verify" => return Some(5),
        "switch-load" => return Some(15),
        "switch-index" => (20, 59),
        "switch-diary" => (80, 19),
        _ => return None,
    };
    let advance = match total {
        None => 0,
        Some(0) => span,
        Some(total) => ((u128::from(done) * u128::from(span) / u128::from(total))
            .min(u128::from(span))) as u8,
    };
    Some(start + advance)
}

fn switch_phase_message(phase: &str, done: u64, total: Option<u64>) -> Option<String> {
    match (phase, done, total) {
        ("switch-diary", done, Some(total)) if total > 0 => {
            Some(format!("switch-diary: {done}/{total}"))
        }
        ("switch-diary", 0, None) | ("switch-diary", _, Some(0)) => Some("switch-diary".to_owned()),
        ("switch-diary", done, None) => Some(format!("switch-diary: {done} processed")),
        _ => None,
    }
}

impl PendingSwitch {
    pub(super) fn prepare(
        &mut self,
        database: &Path,
        epoch: usize,
        stop: &AtomicBool,
    ) -> Result<serde_json::Value> {
        let unavailable = |_| anyhow::anyhow!("operation state unavailable");
        anyhow::ensure!(
            self.job.start().map_err(unavailable)?,
            model_progress::OperationStopped::Cancelled
        );
        self.reservation.enter();
        let scope = self.job.scope();
        let entry = self.job.entry();
        let check = || {
            anyhow::ensure!(
                !stop.load(Ordering::Acquire) && !entry.cancelled().map_err(unavailable)?,
                model_progress::OperationStopped::Cancelled
            );
            rpc_worker::check_sync_context(epoch)?;
            check_mode()?;
            anyhow::ensure!(
                scope.bearer_is_current(),
                "local bearer changed during model switch"
            );
            model_progress::check()
        };
        let progress = |phase: &str, done: u64, total: Option<u64>| {
            if let Some(percent) = switch_phase_percent(phase, done, total) {
                self.job
                    .progress_message(percent, switch_phase_message(phase, done, total))
                    .map_err(unavailable)?;
                #[cfg(test)]
                if phase == "switch-diary" && done > 0 && total.is_none() {
                    // Let the SSE fixture read each revision before the watch channel replaces it.
                    let gate = state::DIARY_PROGRESS_GATE
                        .lock()
                        .map_err(|_| anyhow::anyhow!("diary progress gate poisoned"))?;
                    if let Some(release) = gate.as_ref() {
                        release.recv_timeout(std::time::Duration::from_secs(5))?;
                    }
                }
            }
            Ok(())
        };
        let commit = |final_commit, action: &mut dyn FnMut() -> Result<()>| {
            check()?;
            with_authority(scope, |_| {
                self.job.model_commit(final_commit, || {
                    if final_commit {
                        model_progress::commit_final(action)
                    } else {
                        model_progress::commit(action)
                    }
                })
            })
        };
        let store = rpc_serve::switch_store_fence(&check, || {
            with_authority(scope, |_| LocalStore::open_existing(database))
        })?;
        let target = &mut self.target;
        model_progress::switch_checkpoint(
            &self.task_id,
            Some(("switch-verify", &target.model, 0, None)),
        )?;
        progress("switch-verify", 0, None)?;
        target.validate()?;
        if rpc_serve::shadow_target(&store, target)? {
            rpc_serve::run_shadow_switch(
                &store,
                &self.task_id,
                target,
                check,
                |row| with_authority(scope, |library| library.open_model_switch_row(row)),
                progress,
                commit,
            )
        } else {
            rpc_serve::pause_shadow_serving()?;
            rpc_serve::drain_model_switch_requests(&check)?;
            rpc_serve::switch_store_fence(&check, || {
                let vault = with_authority(scope, |library| Ok(library.model_switch_vault()))?;
                commit(false, &mut || store.queue_selection(target, &self.task_id))?;
                rpc_serve::run_model_switch(
                    &store,
                    &vault,
                    &self.task_id,
                    target,
                    check,
                    progress,
                    commit,
                )
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{switch_phase_message, switch_phase_percent};

    #[test]
    fn switch_phase_message_distinguishes_partial_counts_from_known_totals() {
        for (done, total, expected) in [
            (0, None, "switch-diary"),
            (1, None, "switch-diary: 1 processed"),
            (2, None, "switch-diary: 2 processed"),
            (2, Some(2), "switch-diary: 2/2"),
            (0, Some(0), "switch-diary"),
        ] {
            assert_eq!(
                switch_phase_message("switch-diary", done, total).as_deref(),
                Some(expected)
            );
        }
        assert_eq!(switch_phase_message("switch-index", 1, None), None);
    }

    #[test]
    fn switch_phase_percent_handles_unknown_empty_and_known_totals() {
        for (phase, start, midpoint, end) in [
            ("switch-index", 20, 49, 79),
            ("switch-diary", 80, 89, 99),
        ] {
            assert_eq!(switch_phase_percent(phase, 1, None), Some(start));
            assert_eq!(switch_phase_percent(phase, 0, Some(0)), Some(end));
            assert_eq!(switch_phase_percent(phase, 0, Some(2)), Some(start));
            assert_eq!(switch_phase_percent(phase, 1, Some(2)), Some(midpoint));
            assert_eq!(switch_phase_percent(phase, 3, Some(2)), Some(end));
            assert_eq!(
                switch_phase_percent(phase, u64::MAX, Some(u64::MAX)),
                Some(end)
            );
        }
        assert_eq!(switch_phase_percent("switch-verify", 0, None), Some(5));
        assert_eq!(switch_phase_percent("switch-load", 0, None), Some(15));
        assert_eq!(switch_phase_percent("unknown", 0, None), None);
    }
}
