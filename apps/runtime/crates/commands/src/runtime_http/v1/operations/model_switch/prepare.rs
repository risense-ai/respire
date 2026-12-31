use super::*;
use std::{
    cell::RefCell,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[derive(Default)]
struct ProgressThrottle {
    phase: String,
    last_diary: Option<Instant>,
}

impl ProgressThrottle {
    fn publish(&mut self, phase: &str, done: u64, total: Option<u64>, now: Instant) -> bool {
        if self.phase != phase {
            self.phase = phase.to_owned();
            self.last_diary = None;
        } else if phase == "switch-diary"
            && done > 1
            && total.is_none()
            && self.last_diary.is_some_and(|last| {
                now.saturating_duration_since(last) < Duration::from_millis(100)
            })
        {
            return false;
        }
        if phase == "switch-diary" && total.is_none() {
            self.last_diary = Some(now);
        }
        true
    }
}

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
        Some(total) => {
            ((u128::from(done) * u128::from(span) / u128::from(total)).min(u128::from(span))) as u8
        }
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
        let throttle = RefCell::new(ProgressThrottle::default());
        let progress = |phase: &str, done: u64, total: Option<u64>| {
            check()?;
            if let Some(percent) = switch_phase_percent(phase, done, total) {
                if !throttle
                    .borrow_mut()
                    .publish(phase, done, total, Instant::now())
                {
                    return Ok(());
                }
                let counted = matches!(phase, "switch-index" | "switch-diary");
                let published = entry
                    .progress_status(
                        percent,
                        phase,
                        counted.then_some(done),
                        total.filter(|_| counted),
                        switch_phase_message(phase, done, total),
                    )
                    .map_err(unavailable)?;
                #[cfg(test)]
                if published && phase == "switch-diary" && done > 0 {
                    // Let the SSE fixture read each revision before the watch channel replaces it.
                    state::wait_diary_progress(&self.task_id)?;
                }
                #[cfg(not(test))]
                let _ = published;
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
                |row| with_authority(scope, |library| store.index_input(row, |row| library.open_model_switch_row(row))),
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
    use super::*;

    #[test]
    fn diary_burst_preserves_boundaries_and_throttles_unknown_totals() {
        let mut throttle = ProgressThrottle::default();
        let start = Instant::now();
        assert!(throttle.publish("switch-diary", 0, None, start));
        assert!(throttle.publish("switch-diary", 1, None, start));
        for done in 2..10_000 {
            assert!(!throttle.publish(
                "switch-diary",
                done,
                None,
                start + Duration::from_millis(99)
            ));
        }
        assert!(throttle.publish(
            "switch-diary",
            10_000,
            None,
            start + Duration::from_millis(100)
        ));
        assert!(!throttle.publish(
            "switch-diary",
            10_001,
            None,
            start + Duration::from_millis(199)
        ));
        assert!(throttle.publish(
            "switch-diary",
            10_002,
            None,
            start + Duration::from_millis(200)
        ));
        assert!(throttle.publish(
            "switch-diary",
            10_002,
            Some(10_002),
            start + Duration::from_millis(200)
        ));
        assert!(throttle.publish(
            "switch-diary",
            0,
            Some(0),
            start + Duration::from_millis(200)
        ));
        assert!(throttle.publish(
            "switch-index",
            1,
            Some(2),
            start + Duration::from_millis(200)
        ));
        assert!(throttle.publish("switch-diary", 2, None, start + Duration::from_millis(200)));
        assert!(!throttle.publish("switch-diary", 3, None, start + Duration::from_millis(200)));
        assert!(ProgressThrottle::default().publish("switch-diary", 3, None, start));
    }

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
        for (phase, start, midpoint, end) in
            [("switch-index", 20, 49, 79), ("switch-diary", 80, 89, 99)]
        {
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
