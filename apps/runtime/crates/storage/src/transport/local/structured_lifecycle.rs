//! Test-only local reads and transactional capture policy.
use super::{structured_record, LocalStore};
use anyhow::Result;
use respire_protocol::LocalRecord;

impl LocalStore {
    /// Includes reversible tombstones. A permanently cleared ID has no record.
    pub fn read_record(&self, id: &str) -> Result<Option<LocalRecord>> {
        structured_record::read(&self.connection, id)
    }

    /// Decide capture under the same writer lock as first binding, including
    /// compound edits. Offline writes retain their original destination.
    pub fn put_record(&self, record: &LocalRecord) -> Result<()> {
        let edit = || {
            let bound = self.capture_required()?;
            structured_record::write(&self.connection, record, Some(bound))?;
            if bound {
                self.capture_head(record, false)?;
            }
            Ok(())
        };
        if self.connection.is_autocommit() {
            self.write_transaction(edit)
        } else {
            edit()
        }
    }

}
