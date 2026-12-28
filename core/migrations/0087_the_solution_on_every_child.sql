-- Resolving the children of a parent writes to each person once, and is the solution of every child
-- (docs/domain-rules.md, "Tickets"). A child whose requester is written to on another child of theirs
-- keeps the reply as a message of its own, never sent: `sent_with` is the message that carried it.
-- It counts as a reply wherever replies are counted.
ALTER TABLE messages ADD COLUMN sent_with uuid;

-- Checked on new messages only: no message there before the upgrade has one, so reading them all
-- again, with the table locked, would find nothing.
ALTER TABLE messages
    ADD CONSTRAINT messages_sent_with_another
        FOREIGN KEY (sent_with) REFERENCES messages (id) NOT VALID,
    ADD CONSTRAINT messages_sent_with_another_are_not_sent
        CHECK (sent_with IS NULL
               OR (direction = 'outbound' AND announcement_id IS NULL AND rfc_message_id IS NULL
                   AND sent_at IS NULL AND send_attempts = 0))
        NOT VALID;

-- What waits to be sent. Building it does read every message once, with the table locked: about a
-- second for half a million of them.
DROP INDEX messages_outbox;
CREATE INDEX messages_outbox ON messages (created_at)
    WHERE direction = 'outbound' AND sent_at IS NULL AND sent_with IS NULL;

-- No agent picked an address on a ticket whose reply was sent on another. The rest is as migration
-- 0025 says.
CREATE OR REPLACE FUNCTION ticket_picked_address(ticket uuid) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT m.to_address
    FROM tickets t
    JOIN messages m ON m.ticket_id = t.id AND m.direction = 'outbound'
                       AND m.announcement_id IS NULL AND m.sent_with IS NULL
    JOIN requester_addresses a ON a.address = m.to_address AND a.requester_id = t.requester_id
    WHERE t.id = ticket
    ORDER BY m.created_at DESC, m.id
    LIMIT 1
$$;
