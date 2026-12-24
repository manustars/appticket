-- Since when it is the turn a ticket's state says (docs/domain-rules.md, "Tickets"): on an open
-- ticket, since when the help desk owes the next step, which is the last of its opening, its
-- return to Open and the last message received on it, an automatic one that joined it by itself
-- aside; on a waiting one, since when it waits; on a resolved or closed one, when it was resolved
-- or closed. The core writes it with every change of state and every such message; the ticket
-- list shows it and, in the order of the bench, goes by it.
ALTER TABLE tickets ADD COLUMN turn_since timestamptz;

-- The tickets there are take it from what the database kept: the last change to the state they
-- are in, as recorded for the add-ons since migration 0033, and for an open ticket the last
-- message received on it, when later.
--
-- What cannot be known, and what a ticket takes instead:
-- - A change of state older than that record. A waiting, resolved or closed ticket without a
--   recorded change takes when it last changed in any way, which is that change of state unless
--   the ticket changed in another way afterwards. An open ticket that returned to Open then takes
--   its opening, or the last message received on it when later.
-- - Whether an automatic message joined its ticket by itself, which changed nothing, or an agent
--   attached it from the inbox: none of them counts. Messages received before migration 0071 are
--   not marked as automatic, and count as any other.
WITH changes AS (
    SELECT (data ->> 'ticket_number')::bigint AS number, data ->> 'new_state' AS state,
           max(created_at) AS at
    FROM events
    WHERE kind = 'ticket.state_changed'
    GROUP BY 1, 2
), received AS (
    SELECT ticket_id, max(created_at) AS at
    FROM messages
    WHERE ticket_id IS NOT NULL AND direction = 'inbound' AND NOT automatic
    GROUP BY 1
)
UPDATE tickets t
SET turn_since = CASE
        WHEN t.state = 'open' THEN greatest(t.created_at, c.at, r.at)
        ELSE coalesce(c.at, t.updated_at)
    END
FROM tickets same
LEFT JOIN changes c ON c.number = same.number AND c.state = same.state
LEFT JOIN received r ON r.ticket_id = same.id
WHERE same.id = t.id;

ALTER TABLE tickets
    ALTER COLUMN turn_since SET DEFAULT now(),
    ALTER COLUMN turn_since SET NOT NULL;

-- The order of the bench (`order=bench` of the ticket list): open tickets by the longest wait,
-- then waiting ones by the longest wait, then resolved ones by the latest, then closed ones by
-- the latest, and tickets of the same instant by number. It is one ascending value, the wait or
-- how long ago with each group a million days after the one before, so that a page starts right
-- after the place the one before ended at. The list orders by this very expression
-- (`bench_place` in core/src/http/tickets.rs), which must change with it.
CREATE INDEX tickets_bench_order ON tickets (
    (CASE state
        WHEN 'open' THEN turn_since - timestamptz '2000-01-01 00:00:00+00'
        WHEN 'waiting' THEN turn_since - timestamptz '2000-01-01 00:00:00+00' + interval '1000000 days'
        WHEN 'resolved' THEN timestamptz '2000-01-01 00:00:00+00' - turn_since + interval '2000000 days'
        ELSE timestamptz '2000-01-01 00:00:00+00' - turn_since + interval '3000000 days'
     END),
    number
);

-- The list's own order, the last changed first, with the number to tell apart tickets changed at
-- the same instant: read backwards.
CREATE INDEX tickets_last_changed ON tickets (updated_at, number);
