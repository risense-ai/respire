//! Cloud-only logout retains the verified local library and its REST scope.
use super::*;

impl SoftLogout {
    pub(super) fn finish_local(self, held: &LibraryLock) {
        let outcome = (|| -> anyhow::Result<()> {
            anyhow::ensure!(!self.reply.is_closed(), "logout caller disappeared");
            let _identity = crate::rpc_serve::SCOPE_EXECUTION
                .try_write()
                .map_err(|_| anyhow::anyhow!("logout identity busy"))?;
            anyhow::ensure!(
                held.protects(&self.owner.canonical_profile)?
                    && crate::rpc_worker::wire_generation() == self.owner.generation
                    && !crate::rpc_worker::STOPPING.load(std::sync::atomic::Ordering::Acquire),
                "logout owner changed"
            );
            let valid = respire_app::auth::with_runtime_library(
                &self.owner.canonical_profile,
                |account, epoch, library| {
                    library.local_scope().is_some()
                        && account == self.owner.account
                        && epoch == self.owner.vault_epoch
                },
            )?;
            anyhow::ensure!(valid == Some(true), "logout local authority changed");
            with_bound_native(&self.owner, |native, live| {
                if native.matches(live) {
                    Ok(())
                } else {
                    Err(unauthorized())
                }
            })
            .map_err(|_| anyhow::anyhow!("logout native owner changed"))?;
            let receipt = respire_app::login_transaction::serving_soft_logout(
                held,
                &self.id,
                &self.key,
                &self.params,
            )?;
            anyhow::ensure!(receipt.operation_id == self.id && receipt.outcome ==
                respire_protocol::identity_write_control::HostIdentityWriteOutcome::Committed,
                "logout journal unconfirmed");
            respire_app::auth::clear_runtime_session()?;
            Ok(())
        })();
        let _ = self.reply.send(outcome);
    }
}
