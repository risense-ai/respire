use super::*;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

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
            let Some(percent) = switch_phase_percent(phase, done, total) else {
                return Ok(());
            };
            self.job.progress(percent).map_err(unavailable)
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

fn switch_phase_percent(phase: &str, done: u64, total: Option<u64>) -> Option<u8> {
    Some(match phase {
        "switch-verify" => 5,
        "switch-load" => 15,
        "switch-index" => match total {
            Some(total) if total > 0 => 20 + (done.saturating_mul(59) / total).min(59) as u8,
            Some(_) => 79,
            None => 20,
        },
        "switch-diary" => match total {
            Some(total) if total > 0 => 80 + (done.saturating_mul(19) / total).min(19) as u8,
            Some(_) => 99,
            None => 80,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod percent_tests {
    use super::switch_phase_percent;

    #[test]
    fn switch_diary_percent_handles_unknown_zero_and_known_totals() {
        assert_eq!(switch_phase_percent("switch-diary", 0, None), Some(80));
        assert_eq!(switch_phase_percent("switch-diary", 5, None), Some(80));
        assert_eq!(switch_phase_percent("switch-diary", 0, Some(0)), Some(99));
        assert_eq!(switch_phase_percent("switch-diary", 0, Some(4)), Some(80));
        assert_eq!(switch_phase_percent("switch-diary", 2, Some(4)), Some(89));
        assert_eq!(switch_phase_percent("switch-diary", 4, Some(4)), Some(99));
        assert_eq!(switch_phase_percent("switch-index", 3, None), Some(20));
        assert_eq!(switch_phase_percent("switch-index", 0, Some(0)), Some(79));
        assert_eq!(switch_phase_percent("other", 1, Some(2)), None);
    }
}
