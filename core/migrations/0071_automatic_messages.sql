-- A message a mail system wrote by itself, such as an out-of-office reply, recognised by its
-- headers as it is received (docs/domain-rules.md, "Incoming messages"). Messages already stored
-- stay unmarked.
ALTER TABLE messages ADD COLUMN automatic boolean NOT NULL DEFAULT false;

-- An automatic message is not something the requester wrote: the address it came from is not the
-- one replies go to. The rest is as migration 0061 says.
CREATE OR REPLACE FUNCTION ticket_reply_address(ticket uuid) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT m.from_address
    FROM tickets t
    JOIN messages m ON m.ticket_id = t.id AND m.direction = 'inbound'
    JOIN requester_addresses a ON a.address = m.from_address AND a.requester_id = t.requester_id
    WHERE t.id = ticket
      AND NOT m.automatic
      AND (NOT m.written_in_portal OR m.created_at = t.created_at)
    ORDER BY m.created_at DESC, m.id
    LIMIT 1
$$;
