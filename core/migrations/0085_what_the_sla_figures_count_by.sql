-- What the SLA figures count by, kept as it is when it happens: it cannot be told afterwards.

-- What tells, of a message sorted, whether that was within the inbox time limit (docs/domain-rules.md,
-- "Statistics"; ADR 0019), kept as it leaves the inbox: the limit, the hours it counts in and whom the
-- sender leads to all change afterwards, and what was done then would change with them.
ALTER TABLE messages
    -- By when it should have been sorted, by the limit there was as it was sorted. Null when there was
    -- none or it could not be counted, and on a message sorted before the upgrade.
    ADD COLUMN to_be_sorted_by timestamptz,
    -- The customer it was attributed to in the inbox as it was sorted, whose agents saw it there; null
    -- when only agents with access to all customers did, and on a message sorted before the upgrade.
    ADD COLUMN sorted_for_customer_id uuid REFERENCES customers (id),
    ADD CONSTRAINT messages_limited_were_sorted
        CHECK (sorted_at IS NOT NULL OR num_nonnulls(to_be_sorted_by, sorted_for_customer_id) = 0);

-- Those the statistics count, by when they were sorted: few among all the messages.
CREATE INDEX messages_sorted_with_a_limit ON messages (sorted_at) WHERE to_be_sorted_by IS NOT NULL;

-- By how much a deadline missed was late is counted in the hours it was given in: those of this
-- version, unless it counts at all hours. The ticket takes another version as it moves to another
-- customer or changes priority, and its deadlines from before keep theirs.
ALTER TABLE ticket_deadlines
    -- Always there on a deadline that starts from here on.
    ADD COLUMN sla_version_id uuid REFERENCES sla_versions (id);

-- The deadlines there are take the version their ticket has now, the nearest to theirs there is; none
-- when the ticket has none any more. One missed stays missed: only this is written on it.
ALTER TABLE ticket_deadlines DISABLE TRIGGER missed_deadlines_stay_missed;
UPDATE ticket_deadlines d SET sla_version_id = t.sla_version_id FROM tickets t WHERE t.id = d.ticket_id;
ALTER TABLE ticket_deadlines ENABLE TRIGGER missed_deadlines_stay_missed;
