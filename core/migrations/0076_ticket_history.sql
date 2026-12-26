-- The history of each ticket (docs/domain-rules.md, "Tickets"; ADR 0020): one row for each change
-- of its state, of its priority and of its customer, with the value before and after, the instant
-- and who or what made it. The core writes the row in the transaction that makes the change, and
-- never changes or deletes one. It is apart from the events stored for add-ons, which exist to be
-- delivered.
CREATE TABLE ticket_history (
    -- In the order the changes of a ticket were made in, also when two have the same instant.
    id                bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    ticket_id         uuid NOT NULL REFERENCES tickets (id),
    -- By the core's clock, never before the ticket's opening nor the change before.
    changed_at        timestamptz NOT NULL,
    -- What changed: one of the three, with both its values.
    old_state         text CHECK (old_state IN ('open', 'waiting', 'resolved')),
    new_state         text CHECK (new_state IN ('open', 'waiting', 'resolved', 'closed')),
    old_priority      text CHECK (old_priority IN ('low', 'normal', 'high', 'urgent')),
    new_priority      text CHECK (new_priority IN ('low', 'normal', 'high', 'urgent')),
    old_customer_id   uuid REFERENCES customers (id),
    new_customer_id   uuid REFERENCES customers (id),
    -- Who or what made it: one of the three.
    agent_id          uuid REFERENCES agents (id),
    message_id        uuid REFERENCES messages (id),
    addon_id          uuid REFERENCES addons (id),
    CONSTRAINT ticket_history_one_change CHECK (
        num_nonnulls(new_state, new_priority, new_customer_id) = 1
        AND (old_state IS NULL) = (new_state IS NULL)
        AND (old_priority IS NULL) = (new_priority IS NULL)
        AND (old_customer_id IS NULL) = (new_customer_id IS NULL)
    ),
    CONSTRAINT ticket_history_is_a_change CHECK (
        old_state IS DISTINCT FROM new_state
        OR old_priority IS DISTINCT FROM new_priority
        OR old_customer_id IS DISTINCT FROM new_customer_id
    ),
    CONSTRAINT ticket_history_one_maker CHECK (num_nonnulls(agent_id, message_id, addon_id) = 1)
);

CREATE INDEX ticket_history_of_a_ticket ON ticket_history (ticket_id, id);

-- The changes of state there were, as recorded for the add-ons since migration 0033 (release
-- 0.5.0), whether or not any add-on was told of them; nothing deletes those records. An add-on is
-- recorded by its name, which never changes.
--
-- What cannot be known, and is not in the history: changes of state older than that record, and
-- every change of priority and of customer made until now. Nor is a record that names a ticket, an
-- agent, a message or an add-on there is not, which the core never writes, as it deletes none of
-- them; it is left out rather than made to stop the upgrade.
CREATE TEMPORARY TABLE recorded_changes AS
SELECT t.id AS ticket_id, e.id AS event_id, e.created_at, e.data ->> 'old_state' AS old_state,
       e.data ->> 'new_state' AS new_state, a.id AS agent_id, m.id AS message_id, d.id AS addon_id,
       row_number() OVER (PARTITION BY t.id ORDER BY e.created_at, e.id) AS place
FROM events e
JOIN tickets t ON t.number = (e.data ->> 'ticket_number')::bigint
LEFT JOIN agents a ON e.data -> 'changed_by' ->> 'kind' = 'agent'
                  AND a.id::text = e.data -> 'changed_by' -> 'agent' ->> 'id'
LEFT JOIN messages m ON e.data -> 'changed_by' ->> 'kind' = 'message'
                    AND m.id::text = e.data -> 'changed_by' ->> 'message_id'
LEFT JOIN addons d ON e.data -> 'changed_by' ->> 'kind' = 'addon'
                  AND d.name = e.data -> 'changed_by' ->> 'addon'
WHERE e.kind = 'ticket.state_changed'
  AND num_nonnulls(a.id, m.id, d.id) = 1;

-- The place of a change put back in order, below.
ALTER TABLE recorded_changes ADD COLUMN led_to bigint;
CREATE INDEX recorded_changes_of_a_ticket ON recorded_changes (ticket_id, place);

-- A record has the instant its transaction began, so that of two changes made at the same moment
-- the second can have the earlier one. Where the changes of a ticket do not lead from one to the
-- next and to the state it has, they are put back in order from the last: each is the latest, of
-- those left, that leads to the state the ticket had then. Where no such order is found, as on a
-- ticket whose state was changed past the core, what was recorded stays as it was.
DO $$
DECLARE
    broken record;
    wanted text;
    found record;
BEGIN
    FOR broken IN
        SELECT t.id, t.state, count(*) AS changes
        FROM (SELECT ticket_id, new_state,
                     lead(old_state) OVER (PARTITION BY ticket_id ORDER BY place) AS next_old_state
              FROM recorded_changes) c
        JOIN tickets t ON t.id = c.ticket_id
        GROUP BY t.id, t.state
        HAVING bool_or(c.new_state <> coalesce(c.next_old_state, t.state))
    LOOP
        wanted := broken.state;
        FOR last_place IN REVERSE broken.changes..1 LOOP
            SELECT place, old_state INTO found FROM recorded_changes
            WHERE ticket_id = broken.id AND led_to IS NULL AND new_state = wanted
            ORDER BY place DESC LIMIT 1;
            IF found IS NULL THEN
                UPDATE recorded_changes SET led_to = NULL WHERE ticket_id = broken.id;
                EXIT;
            END IF;
            UPDATE recorded_changes SET led_to = last_place
            WHERE ticket_id = broken.id AND place = found.place;
            wanted := found.old_state;
        END LOOP;
    END LOOP;
END;
$$;

-- In the order they were made in, each at its instant or, if later, at that of the one before.
INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state,
                            agent_id, message_id, addon_id)
SELECT ticket_id, max(created_at) OVER (PARTITION BY ticket_id ORDER BY coalesce(led_to, place)),
       old_state, new_state, agent_id, message_id, addon_id
FROM recorded_changes
ORDER BY ticket_id, coalesce(led_to, place);

DROP TABLE recorded_changes;

-- A row says what happened: it is never changed or deleted, and lasts as long as its ticket, which
-- is not deleted under it either.
CREATE FUNCTION ticket_history_is_kept() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a ticket''s history is never changed or deleted'
        USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER ticket_history_never_changed
    BEFORE UPDATE OR DELETE ON ticket_history
    FOR EACH ROW EXECUTE FUNCTION ticket_history_is_kept();

CREATE TRIGGER ticket_history_not_truncated
    BEFORE TRUNCATE ON ticket_history
    FOR EACH STATEMENT EXECUTE FUNCTION ticket_history_is_kept();

-- A change of a ticket's state, priority or customer is refused unless the last change of it in the
-- history is that very one, from the value it had to the value it gets, the customer that follows
-- the requester's (migration 0005) included: so the core writes the row before the ticket, and no
-- way of changing a ticket can leave it out. Whether the row's instant and maker are the right ones,
-- and whether a row is followed by its change, is for the core.
CREATE FUNCTION tickets_changes_are_in_their_history() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (OLD.state <> NEW.state AND (OLD.state, NEW.state) IS DISTINCT FROM (
            SELECT ROW(h.old_state, h.new_state) FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND h.new_state IS NOT NULL ORDER BY h.id DESC LIMIT 1))
       OR (OLD.priority <> NEW.priority AND (OLD.priority, NEW.priority) IS DISTINCT FROM (
            SELECT ROW(h.old_priority, h.new_priority) FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND h.new_priority IS NOT NULL ORDER BY h.id DESC LIMIT 1))
       OR (OLD.customer_id <> NEW.customer_id
           AND (OLD.customer_id, NEW.customer_id) IS DISTINCT FROM (
            SELECT ROW(h.old_customer_id, h.new_customer_id) FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND h.new_customer_id IS NOT NULL ORDER BY h.id DESC LIMIT 1))
    THEN
        RAISE EXCEPTION 'a change of the state, priority or customer of ticket % is not in its history',
            NEW.number
            USING ERRCODE = 'check_violation', CONSTRAINT = 'tickets_changes_are_in_their_history';
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER tickets_changes_are_in_their_history
    AFTER UPDATE ON tickets
    FOR EACH ROW
    WHEN (OLD.state <> NEW.state OR OLD.priority <> NEW.priority
          OR OLD.customer_id <> NEW.customer_id)
    EXECUTE FUNCTION tickets_changes_are_in_their_history();
