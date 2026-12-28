-- Legacy writers can leave one-way links. Only the JSON array needs a membership
-- index. Order, duplicates and all authoritative values remain on memories.
CREATE INDEX live_supersedes ON memories(supersedes) WHERE deleted=0 AND supersedes<>'';
CREATE INDEX live_superseded_by ON memories(superseded_by) WHERE deleted=0 AND superseded_by<>'';
CREATE TABLE memory_link_index (
    source TEXT NOT NULL, target TEXT NOT NULL, PRIMARY KEY(source, target)
) WITHOUT ROWID;
CREATE INDEX incoming_link ON memory_link_index(target);
INSERT INTO memory_link_index
    SELECT DISTINCT m.id, j.value FROM memories m, json_each(m.see_also) j
    WHERE m.deleted=0 AND m.see_also<>'[]';

CREATE TRIGGER link_insert AFTER INSERT ON memories WHEN NEW.deleted=0 AND NEW.see_also<>'[]'
BEGIN
    INSERT INTO memory_link_index SELECT DISTINCT NEW.id, value FROM json_each(NEW.see_also);
END;
CREATE TRIGGER link_update AFTER UPDATE OF id, deleted, see_also ON memories
WHEN (OLD.see_also<>'[]' OR NEW.see_also<>'[]') AND
    (OLD.id<>NEW.id OR OLD.deleted<>NEW.deleted OR OLD.see_also<>NEW.see_also)
BEGIN
    DELETE FROM memory_link_index WHERE source=OLD.id;
    INSERT INTO memory_link_index SELECT DISTINCT NEW.id, value FROM json_each(NEW.see_also)
        WHERE NEW.deleted=0;
END;
CREATE TRIGGER link_delete AFTER DELETE ON memories WHEN OLD.see_also<>'[]'
BEGIN
    DELETE FROM memory_link_index WHERE source=OLD.id;
END;
