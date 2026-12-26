-- The inbox time limit (docs/domain-rules.md, "SLAs"; ADR 0019) and, for each message that waited
-- in the inbox, when and how an agent sorted it, which tells whether it was within the limit.

-- The time within which a message waiting in the inbox should be sorted: a number with its unit,
-- or none, as after the upgrade.
ALTER TABLE installation_settings
    ADD COLUMN inbox_time_limit_amount integer CHECK (inbox_time_limit_amount >= 1),
    ADD COLUMN inbox_time_limit_unit text CHECK (inbox_time_limit_unit IN ('minutes', 'hours')),
    ADD CONSTRAINT installation_settings_inbox_time_limit
        CHECK ((inbox_time_limit_amount IS NULL) = (inbox_time_limit_unit IS NULL));

ALTER TABLE messages
    -- When an agent sorted it, by the core's clock. Null on a message that still waits, on one
    -- that never waited, and on one attached to a ticket before the upgrade, unless it is known.
    ADD COLUMN sorted_at timestamptz,
    -- What sorting it did: opened a ticket, attached it to one, or discarded it.
    ADD COLUMN sorted_as text CHECK (sorted_as IN ('opened', 'attached', 'discarded'));

-- The messages sorted before the upgrade, where the database knows both when and how. A discarded
-- one says it itself.
UPDATE messages SET sorted_at = discarded_at, sorted_as = 'discarded'
WHERE discarded_at IS NOT NULL;

-- One attached by accepting what an add-on proposed was attached as the proposal was accepted. One
-- attached by hand is not told from a reply that joined its ticket by itself, and stays unknown.
UPDATE messages m SET sorted_at = p.decided_at, sorted_as = 'attached'
FROM proposals p
WHERE p.message_id = m.id AND p.state = 'accepted' AND p.content ->> 'action' = 'attach'
  AND p.decided_at IS NOT NULL AND m.ticket_id IS NOT NULL;

-- A ticket from mail that has no message as old as itself was opened by an agent from a message
-- that waited, whose subject is its title (migration 0074). Where two of its messages could be
-- that one, neither is taken for it.
WITH could_have_opened AS (
    SELECT m.id, t.created_at AS opened_at, count(*) OVER (PARTITION BY t.id) AS of_the_ticket
    FROM messages m
    JOIN tickets t ON t.id = m.ticket_id
    WHERE m.sorted_at IS NULL AND m.direction = 'inbound' AND NOT m.written_in_portal
      AND t.origin = 'mail'
      AND m.created_at < t.created_at
      AND t.title = coalesce(nullif(btrim(m.subject), ''), '(no subject)')
      AND NOT EXISTS (
          SELECT 1 FROM messages routed
          WHERE routed.ticket_id = t.id AND routed.direction = 'inbound'
            AND routed.created_at = t.created_at
      )
)
UPDATE messages m SET sorted_at = c.opened_at, sorted_as = 'opened'
FROM could_have_opened c
WHERE c.id = m.id AND c.of_the_ticket = 1;

ALTER TABLE messages
    ADD CONSTRAINT messages_sorted_when_and_how CHECK ((sorted_at IS NULL) = (sorted_as IS NULL)),
    ADD CONSTRAINT messages_sorted_were_received
        CHECK (sorted_at IS NULL OR (direction = 'inbound' AND NOT written_in_portal)),
    ADD CONSTRAINT messages_sorted_as_they_are CHECK (
        (discarded_at IS NOT NULL) = (sorted_as IS NOT DISTINCT FROM 'discarded')
        AND (sorted_as IS NULL OR sorted_as = 'discarded' OR ticket_id IS NOT NULL)
    );

-- No way out of the inbox can leave out when and how: a message discarded is held to it above, and
-- one that gets its ticket after it was received, here.
CREATE FUNCTION messages_leave_the_inbox_sorted() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a message leaves the inbox with when and how it was sorted'
        USING ERRCODE = 'check_violation';
END;
$$;

CREATE TRIGGER messages_leave_the_inbox_sorted
    AFTER UPDATE OF ticket_id ON messages
    FOR EACH ROW
    WHEN (OLD.ticket_id IS NULL AND NEW.ticket_id IS NOT NULL AND NEW.sorted_at IS NULL)
    EXECUTE FUNCTION messages_leave_the_inbox_sorted();
