-- A message written in the portal changes no address replies go to (docs/domain-rules.md,
-- "People" and "Portal"), except the one that opened a ticket in the portal: replies go to the
-- address the requester signed in with to open it, until they write on the ticket by e-mail. That
-- message is written with its ticket, in one transaction, so it is the one written in the portal at
-- the time the ticket was created; a message written in the portal on a ticket opened otherwise,
-- even before anyone else wrote on it, never is.
CREATE OR REPLACE FUNCTION ticket_reply_address(ticket uuid) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT m.from_address
    FROM tickets t
    JOIN messages m ON m.ticket_id = t.id AND m.direction = 'inbound'
    JOIN requester_addresses a ON a.address = m.from_address AND a.requester_id = t.requester_id
    WHERE t.id = ticket
      AND (NOT m.written_in_portal OR m.created_at = t.created_at)
    ORDER BY m.created_at DESC, m.id
    LIMIT 1
$$;
