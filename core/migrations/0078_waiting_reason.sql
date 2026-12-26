-- Why a ticket waits (docs/domain-rules.md, "Tickets"; ADR 0020): a waiting ticket has a waiting
-- reason, one of three, and no other ticket has one; an intervention agreed for a date has its
-- date, and the other reasons none. Whether the date is past is for the core, which knows today's.
--
-- An older core left running could move no ticket in or out of Waiting from here on, not even for a
-- requester's message. One of before migration 0076 can change no state already, and the core is
-- replaced on upgrade, not rolled. The tickets are locked until this ends: it writes the waiting
-- ones and reads the others once.
ALTER TABLE tickets
    ADD COLUMN waiting_reason text,
    ADD COLUMN agreed_date date;

-- Until now waiting meant that the help desk awaited the customer. That is no change of the ticket:
-- when it last changed, and since when it waits, stay as they are.
UPDATE tickets SET waiting_reason = 'customer' WHERE state = 'waiting';

ALTER TABLE tickets
    ADD CONSTRAINT tickets_waiting_reason_is_known
        CHECK (waiting_reason IN ('customer', 'third_party', 'agreed_intervention')),
    ADD CONSTRAINT tickets_wait_for_a_reason
        CHECK ((state = 'waiting') = (waiting_reason IS NOT NULL)),
    ADD CONSTRAINT tickets_agreed_intervention_has_its_date
        CHECK ((agreed_date IS NOT NULL) = (waiting_reason IS NOT DISTINCT FROM 'agreed_intervention'));

-- The history says with a change to Waiting what the ticket waits for from then on, and keeps a
-- change of the reason, or of its date alone, while the ticket waits as a change of its own, with
-- both its values. A change to Waiting made before this migration has no reason: none was asked
-- for, and the history invents nothing.
ALTER TABLE ticket_history
    ADD COLUMN old_waiting_reason text
        CHECK (old_waiting_reason IN ('customer', 'third_party', 'agreed_intervention')),
    ADD COLUMN old_agreed_date date,
    ADD COLUMN new_waiting_reason text
        CHECK (new_waiting_reason IN ('customer', 'third_party', 'agreed_intervention')),
    ADD COLUMN new_agreed_date date,
    DROP CONSTRAINT ticket_history_one_change,
    DROP CONSTRAINT ticket_history_is_a_change,
    -- The old reason is there only in a change of the reason, and the new one in that and in a
    -- change to Waiting.
    ADD CONSTRAINT ticket_history_one_change CHECK (
        num_nonnulls(new_state, new_priority, new_customer_id, old_waiting_reason) = 1
        AND (old_state IS NULL) = (new_state IS NULL)
        AND (old_priority IS NULL) = (new_priority IS NULL)
        AND (old_customer_id IS NULL) = (new_customer_id IS NULL)
        AND (old_waiting_reason IS NULL OR new_waiting_reason IS NOT NULL)
        AND (new_waiting_reason IS NULL OR old_waiting_reason IS NOT NULL
             OR new_state IS NOT DISTINCT FROM 'waiting')
    ),
    ADD CONSTRAINT ticket_history_is_a_change CHECK (
        old_state IS DISTINCT FROM new_state
        OR old_priority IS DISTINCT FROM new_priority
        OR old_customer_id IS DISTINCT FROM new_customer_id
        OR (old_waiting_reason IS NOT NULL
            AND (old_waiting_reason, old_agreed_date)
                IS DISTINCT FROM (new_waiting_reason, new_agreed_date))
    ),
    ADD CONSTRAINT ticket_history_agreed_intervention_has_its_date CHECK (
        (old_agreed_date IS NOT NULL)
            = (old_waiting_reason IS NOT DISTINCT FROM 'agreed_intervention')
        AND (new_agreed_date IS NOT NULL)
            = (new_waiting_reason IS NOT DISTINCT FROM 'agreed_intervention')
    );

-- As migration 0076 made it, and now also refuses a waiting reason or its date that are not those
-- of the last change of them in the history: the one that put the ticket in Waiting or, on a ticket
-- that was waiting already, a change of the reason from what it had.
CREATE OR REPLACE FUNCTION tickets_changes_are_in_their_history() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (OLD.state <> NEW.state
        AND (OLD.state, NEW.state, NEW.waiting_reason, NEW.agreed_date) IS DISTINCT FROM (
            SELECT ROW(h.old_state, h.new_state, h.new_waiting_reason, h.new_agreed_date)
            FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND h.new_state IS NOT NULL ORDER BY h.id DESC LIMIT 1))
       OR (OLD.state = NEW.state
           AND (OLD.waiting_reason, OLD.agreed_date)
               IS DISTINCT FROM (NEW.waiting_reason, NEW.agreed_date)
           AND (OLD.waiting_reason, OLD.agreed_date, NEW.waiting_reason, NEW.agreed_date)
               IS DISTINCT FROM (
            SELECT ROW(h.old_waiting_reason, h.old_agreed_date,
                       h.new_waiting_reason, h.new_agreed_date)
            FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND h.new_waiting_reason IS NOT NULL
            ORDER BY h.id DESC LIMIT 1))
       OR (OLD.priority <> NEW.priority AND (OLD.priority, NEW.priority) IS DISTINCT FROM (
            SELECT ROW(h.old_priority, h.new_priority) FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND h.new_priority IS NOT NULL ORDER BY h.id DESC LIMIT 1))
       OR (OLD.customer_id <> NEW.customer_id
           AND (OLD.customer_id, NEW.customer_id) IS DISTINCT FROM (
            SELECT ROW(h.old_customer_id, h.new_customer_id) FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND h.new_customer_id IS NOT NULL ORDER BY h.id DESC LIMIT 1))
    THEN
        RAISE EXCEPTION 'a change of the state, waiting reason, priority or customer of ticket % is not in its history',
            NEW.number
            USING ERRCODE = 'check_violation', CONSTRAINT = 'tickets_changes_are_in_their_history';
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER tickets_changes_are_in_their_history ON tickets;
CREATE TRIGGER tickets_changes_are_in_their_history
    AFTER UPDATE ON tickets
    FOR EACH ROW
    WHEN (OLD.state <> NEW.state OR OLD.priority <> NEW.priority
          OR OLD.customer_id <> NEW.customer_id
          OR OLD.waiting_reason IS DISTINCT FROM NEW.waiting_reason
          OR OLD.agreed_date IS DISTINCT FROM NEW.agreed_date)
    EXECUTE FUNCTION tickets_changes_are_in_their_history();
