-- The history of a ticket keeps each change of its assignee too (docs/domain-rules.md, "Tickets";
-- ADR 0020): from whom to whom, nobody being null on one side. Nothing recorded those made until now,
-- the assignee a ticket has included, and the history invents nothing: it is left as it is, and the
-- first change from here on says who the ticket was assigned to before it.
--
-- An older core left running could assign no ticket from here on, nor deactivate an agent who has one.
-- The core is replaced on upgrade, not rolled.
ALTER TABLE ticket_history
    ADD COLUMN old_assignee_id uuid REFERENCES agents (id),
    ADD COLUMN new_assignee_id uuid REFERENCES agents (id),
    -- Why the ticket lost its assignee when nobody asked for that itself: the agent was deactivated,
    -- their customer access no longer has the ticket's customer, or the ticket moved to a customer it
    -- does not have. Null on a change somebody asked for.
    ADD COLUMN unassigned_because text
        CHECK (unassigned_because IN ('agent_deactivated', 'customer_access_changed', 'ticket_moved')),
    DROP CONSTRAINT ticket_history_one_change,
    DROP CONSTRAINT ticket_history_is_a_change,
    DROP CONSTRAINT ticket_history_one_maker,
    -- As migration 0078 made it, and the assignee, of which one side alone is a change.
    ADD CONSTRAINT ticket_history_one_change CHECK (
        num_nonnulls(new_state, new_priority, new_customer_id, old_waiting_reason)
            + (num_nonnulls(old_assignee_id, new_assignee_id) > 0)::int = 1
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
        OR old_assignee_id IS DISTINCT FROM new_assignee_id
        OR (old_waiting_reason IS NOT NULL
            AND (old_waiting_reason, old_agreed_date)
                IS DISTINCT FROM (new_waiting_reason, new_agreed_date))
    ),
    ADD CONSTRAINT ticket_history_why_a_ticket_lost_its_assignee CHECK (
        unassigned_because IS NULL OR (old_assignee_id IS NOT NULL AND new_assignee_id IS NULL)
    ),
    -- One maker, but for an agent deactivated or given another customer access by no agent, as from
    -- the command line: then the tickets they lose name none.
    ADD CONSTRAINT ticket_history_one_maker CHECK (
        num_nonnulls(agent_id, message_id, addon_id) = 1
        OR (num_nonnulls(agent_id, message_id, addon_id) = 0
            AND coalesce(unassigned_because IN ('agent_deactivated', 'customer_access_changed'),
                         false))
    );

-- As migration 0078 made it, and now also refuses a change of the assignee that is not the last one of
-- them in the history.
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
       OR (OLD.assignee_id IS DISTINCT FROM NEW.assignee_id
           AND (OLD.assignee_id, NEW.assignee_id) IS DISTINCT FROM (
            SELECT ROW(h.old_assignee_id, h.new_assignee_id) FROM ticket_history h
            WHERE h.ticket_id = NEW.id AND num_nonnulls(h.old_assignee_id, h.new_assignee_id) > 0
            ORDER BY h.id DESC LIMIT 1))
    THEN
        RAISE EXCEPTION 'a change of the state, waiting reason, priority, customer or assignee of ticket % is not in its history',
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
          OR OLD.agreed_date IS DISTINCT FROM NEW.agreed_date
          OR OLD.assignee_id IS DISTINCT FROM NEW.assignee_id)
    EXECUTE FUNCTION tickets_changes_are_in_their_history();

-- A ticket is opened with no assignee, as its history can refer to it only once it is there: one opened
-- for somebody is assigned to them after, in the same transaction, which the history then says.
CREATE FUNCTION tickets_are_opened_unassigned() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a ticket is opened with no assignee, and assigned after, for its history to say it'
        USING ERRCODE = 'check_violation', CONSTRAINT = 'tickets_are_opened_unassigned';
END;
$$;

CREATE TRIGGER tickets_are_opened_unassigned
    BEFORE INSERT ON tickets
    FOR EACH ROW WHEN (NEW.assignee_id IS NOT NULL)
    EXECUTE FUNCTION tickets_are_opened_unassigned();
