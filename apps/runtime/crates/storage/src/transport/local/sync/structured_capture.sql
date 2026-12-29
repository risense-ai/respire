-- Replace sync_schema.sql capture in place for the v1 reopen catalog. Never
-- backfill structured heads from preserved legacy bytes. Only unsealed edits
-- retain local_payload. Pending envelopes and empty tombstones use NULL.
ALTER TABLE sync_outbox ADD COLUMN local_payload BLOB;
CREATE INDEX sync_outbox_unsealed ON sync_outbox(id,seq DESC) WHERE state='unsealed';
DROP TRIGGER sync_capture_insert;
DROP TRIGGER sync_capture_update;
CREATE TRIGGER sync_capture_insert BEFORE INSERT ON memories
WHEN NEW.dirty=1 AND NEW.content IS NULL
BEGIN
    SELECT RAISE(ABORT,'legacy insert on structured store');
END;
CREATE TRIGGER sync_capture_update BEFORE UPDATE ON memories
WHEN NEW.dirty=1 AND (NEW.ciphertext<>OLD.ciphertext OR NEW.nonce<>OLD.nonce)
BEGIN
    SELECT RAISE(ABORT,'legacy update on structured store');
END;

CREATE TRIGGER sync_snapshot_immutable BEFORE UPDATE OF
    seq,op_id,id,base_rev,parent_op_id,user,updated_at,deleted ON sync_outbox
WHEN OLD.state='unsealed'
BEGIN
    SELECT RAISE(ABORT,'immutable structured snapshot');
END;
CREATE TRIGGER sync_retain_unsealed BEFORE DELETE ON sync_outbox
WHEN OLD.state='unsealed'
BEGIN
    SELECT RAISE(ABORT,'unsealed structured snapshot still pending');
END;
-- An empty purge tombstone enters pending directly. A reversible delete has
-- an authenticated body and follows the same one-way transition as an edit.
CREATE TRIGGER sync_require_seal BEFORE UPDATE OF
    local_payload,ciphertext,nonce,embedding_enc,state ON sync_outbox
WHEN (OLD.state='unsealed' AND
    (OLD.local_payload IS NULL OR OLD.ciphertext<>'' OR OLD.nonce<>'' OR OLD.embedding_enc<>''
     OR NEW.state<>'pending' OR NEW.local_payload IS NOT NULL
     OR NEW.ciphertext='' OR NEW.nonce='' OR NEW.embedding_enc<>''))
 OR (OLD.state<>'unsealed' AND
    (NEW.state='unsealed' OR NEW.local_payload IS NOT OLD.local_payload
     OR NEW.ciphertext<>OLD.ciphertext OR NEW.nonce<>OLD.nonce OR NEW.embedding_enc<>OLD.embedding_enc))
BEGIN
    SELECT RAISE(ABORT,'structured snapshot requires sealing');
END;
