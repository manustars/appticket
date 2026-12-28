-- No ticket changes state by itself (docs/domain-rules.md, "Tickets"; ADR 0020): one that waits for
-- an agreed date stays waiting after it, until an agent or a requester's message changes it. The
-- product, which migration 0086 let return such a ticket to Open, makes no change any more, in the
-- history or in what add-ons are told.
--
-- No release had that return, so only a database that ran the core between two releases can hold one.
-- It is left out of the history and of the events, delivered or not, rather than given to an agent, a
-- message or an add-on that did not make it: nothing else recorded changes, and the ticket stays as it
-- is, in the state it was in.
DELETE FROM event_deliveries d USING events e
WHERE d.event_id = e.id AND e.kind = 'ticket.state_changed'
  AND e.data -> 'changed_by' ->> 'kind' = 'product';

DELETE FROM events
WHERE kind = 'ticket.state_changed' AND data -> 'changed_by' ->> 'kind' = 'product';

-- The history refuses to lose a row (migration 0076), but for this once.
ALTER TABLE ticket_history DISABLE TRIGGER ticket_history_never_changed;
DELETE FROM ticket_history WHERE by_product;
ALTER TABLE ticket_history ENABLE TRIGGER ticket_history_never_changed;

-- As migration 0076 made it: one maker, of three.
ALTER TABLE ticket_history
    DROP CONSTRAINT ticket_history_product_only_returns,
    DROP CONSTRAINT ticket_history_one_maker,
    DROP COLUMN by_product,
    ADD CONSTRAINT ticket_history_one_maker CHECK (num_nonnulls(agent_id, message_id, addon_id) = 1);

-- As migration 0036 made it.
ALTER TABLE events
    DROP CONSTRAINT events_ticket_state_changed_is_a_change,
    ADD CONSTRAINT events_ticket_state_changed_is_a_change CHECK (
        kind <> 'ticket.state_changed' OR (
            jsonb_typeof(data -> 'ticket_number') = 'number'
            AND data ->> 'old_state' IN ('open', 'waiting', 'resolved')
            AND data ->> 'new_state' IN ('open', 'waiting', 'resolved', 'closed')
            AND data ->> 'old_state' <> data ->> 'new_state'
            AND (
                (data -> 'changed_by' ->> 'kind' = 'agent'
                    AND jsonb_typeof(data -> 'changed_by' -> 'agent' -> 'id') = 'string')
                OR (data -> 'changed_by' ->> 'kind' = 'message'
                    AND jsonb_typeof(data -> 'changed_by' -> 'message_id') = 'string')
                OR (data -> 'changed_by' ->> 'kind' = 'addon'
                    AND jsonb_typeof(data -> 'changed_by' -> 'addon') = 'string'
                    AND data ->> 'new_state' = 'resolved')
            )
        ) IS TRUE
    );

-- The index of migration 0086, tickets_waiting_for_a_date, stays: the ticket list finds by it the
-- tickets whose agreed date has passed, which come first among the waiting ones.
