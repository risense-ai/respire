-- Ordinary legacy initialization capture must happen before the first network pull.
-- Authenticated format conversion preserves the existing queue instead.
INSERT INTO sync_outbox (op_id,id,base_rev,user,ciphertext,nonce,updated_at,deleted)
SELECT lower(hex(randomblob(16))),m.id,NULL,m.user,m.ciphertext,m.nonce,m.updated_at,m.deleted
FROM memories m WHERE m.dirty=1 AND NOT EXISTS (
 SELECT 1 FROM sync_outbox o WHERE o.id=m.id AND o.ciphertext=m.ciphertext AND o.nonce=m.nonce
 AND o.updated_at=m.updated_at AND o.deleted=m.deleted AND o.state='pending');
