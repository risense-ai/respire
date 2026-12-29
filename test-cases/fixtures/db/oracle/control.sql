-- Synthetic rows keyed by memory id or pending op_id. The write clocks are
-- generated at runtime. All new business values come from fixture literals.
CREATE TABLE control AS
SELECT id AS version, title, kind, tags, computer, project, created_at, parent_id,
       importance, device, modified_by, 'fixture' AS payload_user,
       CASE WHEN id = 'split' THEN created_at ELSE updated_at END AS payload_updated_at,
       CASE WHEN id = 'split' THEN :unicode ELSE :ascii END AS content,
       CASE WHEN id = 'split' THEN 0.375 ELSE -1.0 END AS emotion,
       CASE WHEN id = 'split' THEN 'earlier' ELSE '' END AS supersedes,
       CASE WHEN id = 'split' THEN 'later' ELSE '' END AS superseded_by,
       CASE WHEN id = 'split' THEN '["b","a","b"]' ELSE '["b","a"]' END AS see_also,
       CASE WHEN id = 'split' THEN '{"future":{"nullable":null,"empty":""}}' ELSE '{}' END AS extensions,
       CASE WHEN id = 'extension' THEN 1 ELSE 0 END AS memory_contract,
       CASE WHEN id = 'extension' THEN '{"path":"fixture","future":{"key":null}}' END AS artifact,
       summary, source_refs, review_at, valid_until, verification
FROM memories
UNION ALL
SELECT op_id, CASE seq WHEN 1 THEN 'original' ELSE 'edited' END,
       CASE seq WHEN 1 THEN ' Context ' ELSE 'context' END,
       '', '', '', '2026-01-01T00:00:00Z', 'parent', 'normal', '', '', 'fixture',
       updated_at, :ascii, -1.0, '', '', '["b","a"]', '{}', 0, NULL, NULL, '[]', NULL, NULL, NULL
FROM sync_outbox;
