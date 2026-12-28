use super::LocalStore;
use anyhow::Result;
use rusqlite::params;

const DIARY_DELTA: &str = "SELECT c.memory_id, CASE WHEN m.deleted=0 AND m.importance='trivial' THEN c.revision END
    FROM retrieval_changes c INDEXED BY retrieval_changes_by_revision
    LEFT JOIN memories m ON m.id=c.memory_id WHERE c.revision>?1";
const DIARY_EXACT: &str = "SELECT coalesce(c.revision,0) FROM memories m
    LEFT JOIN retrieval_changes c ON c.memory_id=m.id
    WHERE m.id=?1 AND m.deleted=0 AND m.importance='trivial'";

const MATCH_TITLE: &str = "SELECT id FROM memories WHERE deleted=0 AND title=?1 LIMIT 2";
const MATCH_SHORT: &str = "SELECT id FROM memories WHERE deleted=0 AND substr(id,1,8)=?1";

const INCOMING: &str =
    "SELECT id, 1 FROM memories WHERE deleted=0 AND supersedes<>'' AND supersedes=?1
    UNION ALL SELECT id, 0 FROM memories WHERE deleted=0 AND superseded_by<>'' AND superseded_by=?1
    UNION ALL SELECT source, 0 FROM memory_link_index WHERE target=?1";

impl LocalStore {
    /// A single SQLite snapshot for explicit exports and import deduplication.
    pub fn visit_active_records(
        &self,
        mut visit: impl FnMut(respire_protocol::LocalRecord) -> Result<()>,
    ) -> Result<()> {
        use super::structured_record::{decode, FIELDS};
        let mut query = self.connection.prepare(&format!(
            "SELECT {FIELDS} FROM memories WHERE deleted=0 ORDER BY id"
        ))?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            visit(decode(row)?.ok_or_else(|| anyhow::anyhow!("missing active record"))?)?;
        }
        Ok(())
    }

    /// Return referring IDs and whether each edge is an active replacement.
    pub fn incoming_links(&self, target: &str) -> Result<Vec<(String, bool)>> {
        let mut query = self.connection.prepare_cached(INCOMING)?;
        let rows = query.query_map([target], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Exact IDs win, then unique titles, then eight Unicode scalars of the ID.
    pub fn matching_active_ids(&self, input: &str) -> Result<Vec<String>> {
        if self.connection.prepare_cached("SELECT 1 FROM memories WHERE id=?1 AND deleted=0")?.exists([input])? {
            return Ok(vec![input.to_owned()]);
        }
        let matches = |sql: &str, value: &str| -> Result<Vec<String>> {
            let mut query = self.connection.prepare_cached(sql)?;
            let rows = query.query_map([value], |row| row.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let titles = matches(MATCH_TITLE, input)?;
        if titles.len() == 1 { return Ok(titles); }
        matches(MATCH_SHORT, &input.chars().take(8).collect::<String>())
    }

    /// Walk only reachable required edges. The pending row replaces the stored root.
    pub fn has_required_cycle(&self, root: &str, refs: &[respire_protocol::SourceRef]) -> Result<bool> {
        let mut stack: Vec<_> = refs.iter().filter(|r| r.required).map(|r| (r.id.clone(), false)).collect();
        if stack.is_empty() { return Ok(false); }
        let mut active = std::collections::HashSet::from([root.to_owned()]);
        let mut complete = std::collections::HashSet::new();
        let mut query = self.connection.prepare_cached(
            "SELECT source_refs FROM memories WHERE id = ?1 AND deleted = 0",
        )?;
        while let Some((id, exiting)) = stack.pop() {
            if exiting {
                active.remove(&id);
                complete.insert(id);
                continue;
            }
            if complete.contains(&id) { continue; }
            if !active.insert(id.clone()) { return Ok(true); }
            let mut rows = query.query([&id])?;
            stack.push((id, true));
            if let Some(row) = rows.next()? {
                let sources: Vec<respire_protocol::SourceRef> = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
                stack.extend(sources.into_iter().filter(|r| r.required).map(|r| (r.id, false)));
            }
        }
        Ok(false)
    }

    pub fn has_active_important_memory(&self) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM memories WHERE deleted = 0 AND importance = 'important')",
            [], |row| row.get(0),
        )?)
    }

    pub fn active_nontrivial_ids(&self) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT id FROM memories WHERE deleted = 0 AND importance <> 'trivial'",
        )?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Cold enumeration includes converted rows predating the change log. Warm
    /// reads include removals and promotions so the caller can prune its cache.
    pub fn diary_revisions(&self, since: Option<i64>) -> Result<Vec<(String, Option<i64>)>> {
        let sql = if since.is_some() {
            DIARY_DELTA
        } else {
            "SELECT m.id, coalesce(c.revision,0) FROM memories m
             LEFT JOIN retrieval_changes c ON c.memory_id=m.id
             WHERE ?1 IS NULL AND m.deleted=0 AND m.importance='trivial'"
        };
        let mut statement = self.connection.prepare_cached(sql)?;
        let rows = statement.query_map([since], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn diary_revision(&self, id: &str) -> Result<Option<i64>> {
        use rusqlite::OptionalExtension;
        Ok(self.connection.prepare_cached(DIARY_EXACT)?
            .query_row([id], |row| row.get(0)).optional()?)
    }

    pub fn active_diary_tracks(&self, id: &str, title: &str) -> Result<Vec<crate::memory::model::StoredMemory>> {
        let sql = format!(
            "{} WHERE deleted = 0 AND (id = ?1 OR title = ?2)",
            self.memory_select()?
        );
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map(params![id, title], Self::row_to_memory)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn diary_entries(
        &self,
        date: Option<&str>,
        day_of: impl Fn(&str) -> String,
    ) -> Result<Vec<respire_protocol::MemoryEntry>> {
        use super::structured_record::{decode, FIELDS};
        let mut statement = self.connection.prepare(&format!(
            "SELECT {FIELDS} FROM memories WHERE deleted=0 AND importance='trivial'
             ORDER BY created_at DESC, id"
        ))?;
        let mut rows = statement.query([])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            if let Some(date) = date {
                if day_of(row.get_ref("created_at")?.as_str()?) != date { continue; }
            }
            let record = decode(row)?.ok_or_else(|| anyhow::anyhow!("missing active diary body"))?;
            entries.push(record.payload.into_entry(record.id).map_err(anyhow::Error::msg)?);
        }
        Ok(entries)
    }

    pub fn active_diary_entries(
        &self,
        date: Option<&str>,
        day_of: impl Fn(&str) -> String,
    ) -> Result<Vec<crate::memory::model::StoredMemory>> {
        let sql = format!(
            "{} WHERE deleted = 0 AND importance = 'trivial' ORDER BY created_at DESC, id",
            self.memory_select()?
        );
        let mut statement = self.connection.prepare(&sql)?;
        let mut rows = statement.query([])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let created: &str = row.get_ref(13)?.as_str()?;
            if date.is_none_or(|date| day_of(created) == date) {
                entries.push(Self::row_to_memory(row)?);
            }
        }
        Ok(entries)
    }

    /// The caller must hold verified authority for this entire active library.
    pub fn active_memory_exact(
        &self,
        full_id: &str,
    ) -> Result<Option<crate::memory::model::StoredMemory>> {
        use rusqlite::OptionalExtension;
        let sql = format!(
            "{} WHERE deleted = 0 AND id = ?1",
            self.memory_select()?
        );
        Ok(self.connection.query_row(&sql, [full_id], Self::row_to_memory).optional()?)
    }

    /// Tombstone exactly one ID; REST identifiers never use the legacy prefix resolver.
    /// The caller must hold verified write authority for this active library.
    pub fn forget_memory_exact(&self, full_id: &str) -> Result<bool> {
        self.write_transaction(|| {
            if self.has_structured_records()? { return self.forget_record_exact(full_id); }
            let stamp = self.edit_stamp(full_id)?;
            Ok(self.connection.execute(
                "UPDATE memories SET deleted = 1, updated_at = ?2, dirty = 1 WHERE id = ?1 AND deleted = 0",
                params![full_id, stamp],
            )? > 0)
        })
    }

    /// Look up any stored row (active or deleted) by exact primary key.
    pub fn memory_exact(
        &self,
        full_id: &str,
    ) -> Result<Option<crate::memory::model::StoredMemory>> {
        use rusqlite::OptionalExtension;
        let sql = format!("{} WHERE id = ?1", self.memory_select()?);
        Ok(self.connection.query_row(&sql, [full_id], Self::row_to_memory).optional()?)
    }

    /// Permanently clear ciphertext and artifacts for one exact ID; never uses prefix or `#` resolution.
    pub fn purge_memory_exact(&self, full_id: &str) -> Result<bool> {
        self.write_transaction(|| {
            let stamp = chrono::Utc::now().to_rfc3339();
            self.clear_entry_rows(full_id, &stamp, true)
        })
    }

    /// Seek using the update index; its implicit rowid suffix breaks equal timestamps.
    /// The caller must hold verified authority for this entire active library.
    pub fn active_memory_page(
        &self,
        limit: usize,
        after: Option<(&str, i64)>,
    ) -> Result<Vec<(i64, respire_protocol::LocalRecord)>> {
        anyhow::ensure!((1..=201).contains(&limit), "invalid memory page size");
        use super::structured_record::{decode, FIELDS};
        let filter = if after.is_some() {
            " AND (updated_at, rowid) < (?2, ?3)"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {FIELDS}, rowid AS page_row_id FROM memories WHERE deleted = 0{filter} ORDER BY updated_at DESC, rowid DESC LIMIT ?1"
        );
        let mut statement = self.connection.prepare(&sql)?;
        let limit = i64::try_from(limit)?;
        let mut rows = match after {
            Some((stamp, row_id)) => statement.query(params![limit, stamp, row_id])?,
            None => statement.query([limit])?,
        };
        let mut page = Vec::new();
        while let Some(row) = rows.next()? {
            let record = decode(row)?.ok_or_else(|| anyhow::anyhow!("missing active record"))?;
            page.push((row.get("page_row_id")?, record));
        }
        Ok(page)
    }
}

pub struct ScopedQueryLogRow {
    pub id: i64,
    pub recorded_at: String,
    pub candidate_count: i64,
    pub adopted_count: i64,
    pub good_count: i64,
    pub bad_count: i64,
}

pub struct ScopedReviewRow {
    pub sequence: i64,
    pub record_revision: String,
    pub action: String,
    pub happened_at: String,
}

impl LocalStore {
    /// Return only allowlisted metadata and count aggregates from one snapshot.
    pub fn scoped_query_log(
        &self,
        limit: usize,
    ) -> Result<(Vec<ScopedQueryLogRow>, super::QueryLogStats)> {
        anyhow::ensure!((1..=200).contains(&limit), "invalid query-log limit");
        let mut statement = self.connection.prepare(
            "WITH totals AS (
                 SELECT COUNT(*) AS total,
                        COUNT(CASE WHEN adopted != '[]' THEN 1 END) AS with_adopted,
                        COUNT(CASE WHEN candidates = '[]' THEN 1 END) AS empty_candidates,
                        COALESCE(SUM(CASE WHEN json_valid(good_ids) THEN json_array_length(good_ids) ELSE 0 END), 0) AS good_total,
                        COALESCE(SUM(CASE WHEN json_valid(bad_ids) THEN json_array_length(bad_ids) ELSE 0 END), 0) AS bad_total
                 FROM query_log
             ), page AS (
                 SELECT id, ts,
                        CASE WHEN json_valid(candidates) THEN json_array_length(candidates) ELSE 0 END AS candidates,
                        CASE WHEN json_valid(adopted) THEN json_array_length(adopted) ELSE 0 END AS adopted,
                        CASE WHEN json_valid(good_ids) THEN json_array_length(good_ids) ELSE 0 END AS good,
                        CASE WHEN json_valid(bad_ids) THEN json_array_length(bad_ids) ELSE 0 END AS bad
                 FROM query_log ORDER BY id DESC LIMIT ?1
             )
             SELECT page.id, page.ts, page.candidates, page.adopted, page.good, page.bad,
                    total, with_adopted, empty_candidates, good_total, bad_total
             FROM totals LEFT JOIN page ON TRUE ORDER BY page.id DESC",
        )?;
        let mut rows = statement.query([i64::try_from(limit)?])?;
        let mut page = Vec::new();
        let mut totals = None;
        while let Some(row) = rows.next()? {
            if totals.is_none() {
                totals = Some(super::QueryLogStats {
                    total: row.get(6)?,
                    with_adopted: row.get(7)?,
                    empty_candidates: row.get(8)?,
                    good_total: row.get(9)?,
                    bad_total: row.get(10)?,
                    top: Vec::new(),
                });
            }
            if let Some(id) = row.get(0)? {
                page.push(ScopedQueryLogRow {
                    id,
                    recorded_at: row.get(1)?,
                    candidate_count: row.get(2)?,
                    adopted_count: row.get(3)?,
                    good_count: row.get(4)?,
                    bad_count: row.get(5)?,
                });
            }
        }
        Ok((
            page,
            totals.ok_or_else(|| anyhow::anyhow!("missing query-log aggregate"))?,
        ))
    }

    pub fn scoped_review_history(&self, id: &str, limit: usize) -> Result<Vec<ScopedReviewRow>> {
        anyhow::ensure!(
            !id.is_empty() && (1..=200).contains(&limit),
            "invalid review filter"
        );
        let mut statement = self.connection.prepare(
            "SELECT seq,record_revision,action,happened_at
             FROM review_history WHERE entry_id=?1 ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![id, i64::try_from(limit)?], |row| {
            Ok(ScopedReviewRow {
                sequence: row.get(0)?,
                record_revision: row.get(1)?,
                action: row.get(2)?,
                happened_at: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn diary_delta_and_fragment_lookup_use_indexed_rows() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open(&dir.path().join("library.db"))?;
        store.install_structured_source()?;
        store.connection.execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
        store.connection.execute_batch(
            "INSERT INTO memories(id,importance,deleted,dirty) VALUES
             ('a','trivial',0,0),('b','trivial',0,0),('other','important',0,0)"
        )?;
        let cursor = store.retrieval_revision()?;
        store.connection.execute("UPDATE memories SET content='tail' WHERE id='a'", [])?;
        let revision = store.diary_revision("a")?.expect("edited diary");
        assert!(revision > cursor);
        assert_eq!(store.diary_revisions(Some(cursor))?, [("a".into(), Some(revision))]);
        for (sql, arg) in [(DIARY_DELTA, cursor.to_string()), (DIARY_EXACT, "a".into())] {
            let mut statement = store.connection.prepare(sql)?;
            let mut rows = statement.query([arg])?;
            assert!(rows.next()?.is_some());
            assert!(rows.next()?.is_none());
            drop(rows);
            assert_eq!(statement.get_status(rusqlite::StatementStatus::FullscanStep), 0);
        }
        store.connection.execute("UPDATE memories SET importance='important' WHERE id='a'", [])?;
        assert_eq!(store.diary_revisions(Some(revision))?, [("a".into(), None)]);
        assert_eq!(store.diary_revision("a")?, None);
        Ok(())
    }

    #[test]
    fn one_way_links_use_scoped_indexes_and_follow_tombstones() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open(&dir.path().join("library.db"))?;
        store.install_structured_source()?;
        store.connection.execute_batch(
            r#"INSERT INTO memories(id,see_also,supersedes,dirty)
            VALUES ('a','["b","b"]','b',0)"#,
        )?;
        assert_eq!(store.incoming_links("b")?.len(), 2);
        store
            .connection
            .execute_batch("UPDATE memories SET deleted=1 WHERE id='a'")?;
        assert!(store.incoming_links("b")?.is_empty());
        store
            .connection
            .execute_batch("UPDATE memories SET deleted=0 WHERE id='a'")?;
        assert_eq!(store.incoming_links("b")?.len(), 2);
        let mut plan = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {INCOMING}"))?;
        let lines = plan
            .query_map(["b"], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("SEARCH"))
                .count(),
            3,
            "{lines:?}"
        );
        assert!(!lines.iter().any(|line| line.contains("SCAN")));
        Ok(())
    }

    #[test]
    fn scoped_resolution_uses_indexes_and_preserves_title_priority() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open(&dir.path().join("library.db"))?;
        store.install_structured_source()?;
        store.connection.execute_batch("INSERT INTO memories(id,title,deleted,dirty) VALUES
            ('abcdefgh-1','root',0,0),('abcdefgh-2','root',0,0),('third','abcdefgh',0,0),
            ('fourth','third',0,0),('gone','root',1,0)")?;
        assert_eq!(store.matching_active_ids("third")?, ["third"]);
        assert_eq!(store.matching_active_ids("abcdefgh")?, ["third"]);
        assert_eq!(store.matching_active_ids("abcdefgh-missing")?.len(), 2);
        assert!(store.matching_active_ids("root")?.is_empty());
        for sql in [MATCH_TITLE, MATCH_SHORT] {
            let plan: String = store.connection.query_row(&format!("EXPLAIN QUERY PLAN {sql}"),
                ["abcdefgh"], |row| row.get(3))?;
            assert!(plan.contains("SEARCH memories USING INDEX"), "{plan}");
        }
        Ok(())
    }

    #[test]
    fn required_cycle_reads_only_reachable_active_edges() -> Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch("CREATE TABLE memories(id TEXT PRIMARY KEY, deleted INTEGER, source_refs TEXT);
            INSERT INTO memories VALUES ('unrelated',0,'broken'),('deleted',1,'broken');")?;
        let edge = |id: &str| respire_protocol::SourceRef {
            id: id.into(), revision: String::new(), required: true, unknown_fields: Default::default(),
        };
        for (id, target) in [("b", "c"), ("c", "a")] {
            connection.execute("INSERT INTO memories VALUES (?1,0,?2)",
                params![id, serde_json::to_string(&[edge(target)])?])?;
        }
        let store = LocalStore { connection };
        assert!(store.has_required_cycle("a", &[edge("b")])?);
        assert!(!store.has_required_cycle("x", &[edge("b"), edge("c"), edge("deleted")])?);
        assert!(!store.has_required_cycle("a", &[respire_protocol::SourceRef { required: false, ..edge("b") }])?);
        assert!(store.has_required_cycle("x", &[edge("unrelated")]).is_err());
        Ok(())
    }

    #[test]
    fn active_importance_reads_exclude_tombstones_and_trivial_rows() -> Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE memories(id TEXT, deleted INTEGER, importance TEXT);
             INSERT INTO memories VALUES ('gone',1,'important'), ('diary',0,'trivial'),
                ('regular',0,'normal'), ('removed',1,'normal');",
        )?;
        let store = LocalStore { connection };
        assert!(!store.has_active_important_memory()?);
        assert_eq!(store.active_nontrivial_ids()?, ["regular"]);
        store.connection.execute("INSERT INTO memories VALUES ('live',0,'important')", [])?;
        assert!(store.has_active_important_memory()?);
        let mut ids = store.active_nontrivial_ids()?;
        ids.sort();
        assert_eq!(ids, ["live", "regular"]);
        Ok(())
    }

    #[test]
    fn bounded_page_and_whole_totals_exclude_private_columns() -> Result<()> {
        // The table deliberately has none of the private query columns.
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE query_log(id INTEGER PRIMARY KEY, ts TEXT, candidates TEXT,
                 adopted TEXT, good_ids TEXT, bad_ids TEXT);
             INSERT INTO query_log VALUES (1,'first','[]','[]','[]','[]');
             INSERT INTO query_log VALUES (2,'second','[\"candidate\"]',
                 '[\"adopted\"]','[\"good\"]','[]');",
        )?;
        let store = LocalStore { connection };
        let (page, totals) = store.scoped_query_log(1)?;
        assert_eq!(page.len(), 1);
        assert_eq!(
            (page[0].id, page[0].candidate_count, page[0].good_count),
            (2, 1, 1)
        );
        assert_eq!(
            (totals.total, totals.with_adopted, totals.empty_candidates),
            (2, 1, 1)
        );
        assert_eq!((totals.good_total, totals.bad_total), (1, 0));
        assert!(store.scoped_query_log(0).is_err());
        assert!(store.scoped_query_log(201).is_err());
        store.connection.execute("DELETE FROM query_log", [])?;
        let (page, totals) = store.scoped_query_log(200)?;
        assert!(page.is_empty());
        assert_eq!(totals.total, 0);
        Ok(())
    }

    #[test]
    fn active_memory_reads_use_full_ids_tombstones_and_stable_ties() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = LocalStore::open(&temp.path().join("library.db"))?;
        for (id, stamp) in [("abc-older", "1"), ("abc-first", "2"), ("abc-last", "2")] {
            let mut row = crate::memory::model::StoredMemory::new_pending(id.into(), "owner".into());
            row.updated_at = stamp.into();
            store.put_inner(&row, false)?;
        }
        store.connection.execute("UPDATE memories SET deleted=1 WHERE id='abc-older'", [])?;

        assert!(store.active_memory_exact("abc")?.is_none());
        assert!(store.active_memory_exact("abc-older")?.is_none());
        assert!(store.active_memory_exact("abc-first")?.is_some());
        let tx = store.connection.unchecked_transaction()?;
        super::super::schema::add_structured_columns(&tx)?;
        tx.execute("UPDATE memories SET content='full body',payload_user='author',payload_updated_at='inner'", [])?;
        tx.commit()?;
        let first = store.active_memory_page(1, None)?;
        let (row_id, first) = first.first().ok_or_else(|| anyhow::anyhow!("empty first page"))?;
        assert_eq!(first.id, "abc-last");
        assert_eq!(first.payload.content, "full body");
        assert_eq!(first.payload.updated_at, "inner");
        let next = store.active_memory_page(201, Some((&first.updated_at, *row_id)))?;
        assert_eq!(next.iter().map(|(_, row)| row.id.as_str()).collect::<Vec<_>>(), ["abc-first"]);
        assert!(store.active_memory_page(202, None).is_err());
        assert!(!store.forget_memory_exact("abc")?);
        assert!(!store.forget_memory_exact("abc-%")?);
        assert!(!store.forget_memory_exact("missing")?);
        assert!(store.active_memory_exact("abc-first")?.is_some());
        store.connection.execute(
            "UPDATE memories SET updated_at = '2026-01-01T00:00:00Z' WHERE id = 'abc-first'", [],
        )?;
        assert!(store.forget_memory_exact("abc-first")?);
        assert!(!store.forget_memory_exact("abc-first")?);
        assert!(store.active_memory_exact("abc-first")?.is_none());
        assert!(store.active_memory_exact("abc-last")?.is_some());
        let (deleted, dirty, stamp): (bool, bool, String) = store.connection.query_row(
            "SELECT deleted, dirty, updated_at FROM memories WHERE id = 'abc-first'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert!(deleted && !dirty);
        assert!(crate::transport::timestamp_after(Some(&stamp)).is_ok());
        assert!(stamp.as_str() > "2026-01-01T00:00:00Z");
        assert_eq!(store.sync_counts()?.0, 0);
        Ok(())
    }

    #[test]
    fn review_filter_is_exact_and_page_is_newest_first() -> Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE review_history(seq INTEGER PRIMARY KEY, entry_id TEXT,
                record_revision TEXT, action TEXT, happened_at TEXT);
             INSERT INTO review_history VALUES (1,'entry','a','approve','first'),
                (2,'other','b','approve','second'), (3,'entry','c','approve','third');",
        )?;
        let store = LocalStore { connection };
        let page = store.scoped_review_history("entry", 1)?;
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].sequence, 3);
        assert!(store.scoped_review_history("ent", 1)?.is_empty());
        assert!(store.scoped_review_history("", 1).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod benchmark;
