//! Isolated Preview fixtures. Keep the v1 event format and version the source digest.
use super::{LocalStore, Result, ZERO};
use crate::transport::local::schema;

#[cfg(test)]
#[path = "structured_source_tests.rs"]
mod tests;

// Frozen v2 JSON array order. JSON-valued columns remain exact SQL strings.
const BUSINESS: &[&str] = &[
    "id",
    "user",
    "updated_at",
    "deleted",
    "kind",
    "tags",
    "title",
    "project",
    "computer",
    "created_at",
    "parent_id",
    "importance",
    "device",
    "modified_by",
    "content",
    "payload_user",
    "payload_updated_at",
    "emotion",
    "supersedes",
    "see_also",
    "extensions",
];
const REVIEW: &[&str] = &[
    "memory_contract",
    "summary",
    "source_refs",
    "valid_until",
    "review_at",
    "artifact",
    "verification",
];

fn changed(fields: &[&str]) -> String {
    fields
        .iter()
        .map(|name| format!("OLD.{name} IS NOT NEW.{name}"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn digest(row: &str, fields: &[&str]) -> String {
    let values = fields
        .iter()
        .map(|name| format!("{row}.{name}"))
        .collect::<Vec<_>>()
        .join(",");
    format!("rsrs_witness_source_v2(json_array({values}))")
}

impl LocalStore {
    /// Verify the prefix once at cutover, never on individual writes.
    pub fn install_structured_source(&self) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        anyhow::ensure!(self.witness_verify()?.intact, "broken witness prefix");
        schema::add_structured_columns(&tx)?;
        Self::install_structured_triggers(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::transport::local) fn install_structured_triggers(tx: &rusqlite::Transaction<'_>) -> Result<()> {
        tx.execute_batch(include_str!("structured_links.sql"))?;
        let fields = [BUSINESS, REVIEW, &["superseded_by"]].concat();
        let columns = fields.join(",");
        let source_changed = changed(&fields);
        // Keep the v1 reopen guard's names. Give superseded_by, review and
        // remaining fields disjoint ownership of the same snapshot token.
        tx.execute_batch(&format!(
            "DROP TRIGGER memory_revision_update;
             DROP TRIGGER memory_metadata_revision_update;
             DROP TRIGGER retrieval_memory_update;
             CREATE TRIGGER memory_metadata_revision_update AFTER UPDATE OF {review} ON memories
             WHEN OLD.superseded_by IS NEW.superseded_by AND ({review_changed}) BEGIN
                 UPDATE meta SET value=lower(hex(randomblob(16))) WHERE key='memory_revision_v1';
             END;
             CREATE TRIGGER memory_revision_update AFTER UPDATE OF {business} ON memories
             WHEN OLD.superseded_by IS NEW.superseded_by AND NOT ({review_changed})
               AND ({business_changed}) BEGIN
                 UPDATE meta SET value=lower(hex(randomblob(16))) WHERE key='memory_revision_v1';
             END;
             CREATE TRIGGER retrieval_memory_update AFTER UPDATE OF {columns} ON memories
             WHEN {source_changed} BEGIN
                 UPDATE retrieval_revision SET revision=revision+1 WHERE singleton=1;
                 INSERT INTO retrieval_changes SELECT NEW.id,revision FROM retrieval_revision WHERE singleton=1
                 ON CONFLICT(memory_id) DO UPDATE SET revision=excluded.revision;
             END;",
            review = REVIEW.join(","), review_changed = changed(REVIEW),
            business = BUSINESS.join(","), business_changed = changed(BUSINESS),
        ))?;
        let before = digest("OLD", &fields);
        let after = digest("NEW", &fields);
        let update = format!("UPDATE OF {columns} ON memories WHEN {source_changed}");
        let action = "CASE WHEN NEW.deleted=1 AND OLD.content IS NOT NULL AND NEW.content IS NULL THEN 'purge'
                           WHEN OLD.deleted IS NOT NEW.deleted AND NEW.deleted=1 THEN 'tombstone'
                           WHEN OLD.deleted IS NOT NEW.deleted AND NEW.deleted=0 THEN 'restore'
                           WHEN OLD.parent_id IS NOT NEW.parent_id THEN 'attach'
                           ELSE 'update' END";
        for (name, event, operation, entry, previous, old, new) in [
            (
                "insert",
                "INSERT ON memories",
                "'create'",
                "NEW.id",
                "''",
                "NULL",
                after.as_str(),
            ),
            (
                "update", &update, action, "NEW.id", "OLD.id", &before, &after,
            ),
            (
                "delete",
                "DELETE ON memories",
                "'prune'",
                "OLD.id",
                "OLD.id",
                &before,
                "NULL",
            ),
        ] {
            // Materialize one event so each non-null side is hashed once.
            tx.execute_batch(&format!(
                "DROP TRIGGER witness_source_{name}_v1;
                 CREATE TRIGGER witness_source_{name}_v1 AFTER {event} BEGIN
                   INSERT INTO witness_log(schema_version,library_id,seq,ts,action,entry_id,
                                           previous_entry_id,before_digest,after_digest,prev,hash)
                   WITH event AS MATERIALIZED (
                     SELECT (SELECT value FROM meta WHERE key='witness_library_id_v1') AS library,
                            COALESCE((SELECT MAX(seq) FROM witness_log),0)+1 AS sequence,
                            strftime('%Y-%m-%dT%H:%M:%fZ','now') AS stamp,
                            {operation} AS operation,{entry} AS entry,{previous} AS previous_entry,
                            {old} AS before_hash,{new} AS after_hash,
                            COALESCE((SELECT hash FROM witness_log ORDER BY seq DESC LIMIT 1),'{ZERO}') AS previous_hash
                   ) SELECT 1,event.*,rsrs_witness_event_v1(library,sequence,stamp,operation,entry,
                                previous_entry,before_hash,after_hash,previous_hash) FROM event;
                 END;"
            ))?;
        }
        Ok(())
    }
}
