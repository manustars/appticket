-- A ticket waiting for an intervention agreed for a date returns to Open by itself on that day
-- (docs/domain-rules.md, "Tickets"; ADR 0020): the first change of a ticket that nobody makes, and
-- the only one, whose maker in the history and in what add-ons are told is the product itself.
--
-- An add-on of the version before goes on as it did: the SDK it was built with reads this maker as
-- one it does not know, and leaves out the waiting reason that a change to Waiting now says. An
-- older core left running changes tickets as before, and returns none.
ALTER TABLE ticket_history
    ADD COLUMN by_product boolean NOT NULL DEFAULT false,
    -- As before, one maker, now of four.
    DROP CONSTRAINT ticket_history_one_maker,
    ADD CONSTRAINT ticket_history_one_maker
        CHECK (num_nonnulls(agent_id, message_id, addon_id) + by_product::int = 1),
    ADD CONSTRAINT ticket_history_product_only_returns
        CHECK (NOT by_product OR (old_state = 'waiting' AND new_state = 'open') IS TRUE);

-- As migration 0036 made it, and the product as a maker, which only returns a ticket to Open.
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
                OR (data -> 'changed_by' ->> 'kind' = 'product'
                    AND data ->> 'old_state' = 'waiting' AND data ->> 'new_state' = 'open')
            )
        ) IS TRUE
    );

-- The tickets that wait for a date, few among all, which the core looks for every minute.
CREATE INDEX tickets_waiting_for_a_date ON tickets (agreed_date) WHERE agreed_date IS NOT NULL;
