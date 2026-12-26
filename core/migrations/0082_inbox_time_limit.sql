-- The inbox time limit (docs/domain-rules.md, "SLAs"; ADR 0019) and, for each message that waited
-- in the inbox, when and how an agent sorted it, which tells whether it was within the limit.
--
-- An older core left running could sort no message from here on: it would open no ticket from one,
-- attach none and discard none, as it does not write when and how. The core is replaced on upgrade,
-- not rolled.

-- The time within which a message waiting in the inbox should be sorted: a number with its unit,
-- or none, as after the upgrade.
ALTER TABLE installation_settings
    ADD COLUMN inbox_time_limit_amount integer CHECK (inbox_time_limit_amount >= 1),
    ADD COLUMN inbox_time_limit_unit text CHECK (inbox_time_limit_unit IN ('minutes', 'hours')),
    ADD CONSTRAINT installation_settings_inbox_time_limit
        CHECK ((inbox_time_limit_amount IS NULL) = (inbox_time_limit_unit IS NULL));

ALTER TABLE messages
    -- When an agent sorted it, by the core's clock. Null on a message that still waits, on one
    -- that never waited, and on one put on a ticket before the upgrade, unless it is known.
    ADD COLUMN sorted_at timestamptz,
    -- What sorting it did: opened a ticket, attached it to one, or discarded it.
    ADD COLUMN sorted_as text CHECK (sorted_as IN ('opened', 'attached', 'discarded'));

-- The messages sorted before the upgrade, where the database knows both when and how. A discarded
-- one says it itself.
UPDATE messages SET sorted_at = discarded_at, sorted_as = 'discarded'
WHERE discarded_at IS NOT NULL;

-- One sorted by accepting what an add-on proposed: the proposal says what was done, a ticket opened
-- from the message has when in its own opening, and one was attached as the proposal was accepted.
-- One sorted by hand is not told from one that joined its ticket by itself, whatever its subject and
-- the ticket's title say, and stays unknown.
UPDATE messages m
SET sorted_at = CASE p.content ->> 'action' WHEN 'attach' THEN p.decided_at ELSE t.created_at END,
    sorted_as = CASE p.content ->> 'action' WHEN 'attach' THEN 'attached' ELSE 'opened' END
FROM proposals p, tickets t
WHERE p.message_id = m.id AND p.state = 'accepted' AND p.decided_at IS NOT NULL
  AND p.content ->> 'action' IN ('attach', 'open_ticket') AND t.id = m.ticket_id;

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
