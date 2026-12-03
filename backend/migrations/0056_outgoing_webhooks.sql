CREATE TABLE outgoing_webhooks (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    destination_ciphertext bytea NOT NULL CHECK (octet_length(destination_ciphertext) <= 2064),
    destination_nonce bytea NOT NULL CHECK (octet_length(destination_nonce) = 12),
    destination_host text NOT NULL CHECK (octet_length(destination_host) <= 253),
    events text[] NOT NULL CHECK (cardinality(events) BETWEEN 1 AND 2 AND events <@ ARRAY['message.created','member.joined']::text[]),
    enabled boolean NOT NULL DEFAULT true,
    dropped_events bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX outgoing_webhooks_community_idx ON outgoing_webhooks(community_id,created_at,id);

CREATE TABLE outgoing_webhook_deliveries (
    id uuid PRIMARY KEY,
    webhook_id uuid NOT NULL REFERENCES outgoing_webhooks(id) ON DELETE CASCADE,
    event_type text NOT NULL,
    payload jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    attempts integer NOT NULL DEFAULT 0,
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    claimed_until timestamptz,
    claim_token uuid,
    completed_at timestamptz,
    last_status integer,
    outcome text CHECK (outcome IS NULL OR outcome IN ('delivered','failed'))
);
CREATE INDEX outgoing_webhook_pending_idx ON outgoing_webhook_deliveries(next_attempt_at,id) WHERE completed_at IS NULL;
CREATE INDEX outgoing_webhook_pending_hook_idx ON outgoing_webhook_deliveries(webhook_id) WHERE completed_at IS NULL;
CREATE INDEX outgoing_webhook_history_idx ON outgoing_webhook_deliveries(webhook_id,created_at DESC,id DESC);
CREATE INDEX outgoing_webhook_cleanup_idx ON outgoing_webhook_deliveries(created_at,id);

-- The trigger runs in the same transaction as the source event. Payloads carry
-- identifiers only, so community-level integrations do not disclose channel text.
CREATE FUNCTION queue_outgoing_message() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE hook_id uuid;
BEGIN
  FOR hook_id IN SELECT w.id FROM community_channels c JOIN outgoing_webhooks w ON w.community_id=c.community_id WHERE c.conversation_id=NEW.conversation_id AND w.enabled AND 'message.created'=ANY(w.events) ORDER BY w.id FOR UPDATE OF w LOOP
    IF (SELECT count(*) FROM outgoing_webhook_deliveries WHERE webhook_id=hook_id AND completed_at IS NULL) >= 10000 THEN
      UPDATE outgoing_webhooks SET dropped_events=dropped_events+1 WHERE id=hook_id;
    ELSE
    INSERT INTO outgoing_webhook_deliveries(id,webhook_id,event_type,payload)
    SELECT gen_random_uuid(),hook_id,'message.created',jsonb_build_object('message_id',NEW.id,'conversation_id',NEW.conversation_id,'sequence',NEW.sequence,'community_id',c.community_id) FROM community_channels c WHERE c.conversation_id=NEW.conversation_id;
    END IF;
  END LOOP;
    RETURN NEW;
END $$;
CREATE TRIGGER outgoing_message_created AFTER INSERT ON messages FOR EACH ROW EXECUTE FUNCTION queue_outgoing_message();

CREATE FUNCTION queue_outgoing_member() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE hook_id uuid;
BEGIN
  FOR hook_id IN SELECT w.id FROM outgoing_webhooks w WHERE w.community_id=NEW.community_id AND w.enabled AND 'member.joined'=ANY(w.events) ORDER BY w.id FOR UPDATE OF w LOOP
    IF (SELECT count(*) FROM outgoing_webhook_deliveries WHERE webhook_id=hook_id AND completed_at IS NULL) >= 10000 THEN
      UPDATE outgoing_webhooks SET dropped_events=dropped_events+1 WHERE id=hook_id;
    ELSE
    INSERT INTO outgoing_webhook_deliveries(id,webhook_id,event_type,payload)
    VALUES(gen_random_uuid(),hook_id,'member.joined',jsonb_build_object('user_id',NEW.user_id,'community_id',NEW.community_id));
    END IF;
  END LOOP;
    RETURN NEW;
END $$;
CREATE TRIGGER outgoing_member_joined AFTER INSERT ON community_members FOR EACH ROW EXECUTE FUNCTION queue_outgoing_member();
