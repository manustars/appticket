-- A ticket's solution deadline stops while the ticket waits, and a ticket closed ends the deadlines
-- it still has, as neither met nor missed when they were not past (docs/domain-rules.md, "SLAs";
-- ADR 0019).
--
-- An older core left running could not read a stopped deadline from here on; the core is replaced on
-- upgrade, not rolled.
ALTER TABLE ticket_deadlines
    -- None while its time is stopped, nor afterwards on one that ended while it was.
    ALTER COLUMN due_at DROP NOT NULL,
    -- The working time already used when it stopped: what is left of working_seconds counts again
    -- from when it runs on, which gives it a new due instant.
    ADD COLUMN used_microseconds bigint,
    ADD CONSTRAINT ticket_deadlines_due_unless_stopped
        CHECK ((due_at IS NULL) = (used_microseconds IS NOT NULL)),
    ADD CONSTRAINT ticket_deadlines_uses_the_time_it_was_given
        CHECK (used_microseconds BETWEEN 0 AND working_seconds * 1000000),
    DROP CONSTRAINT ticket_deadlines_outcome_check,
    ADD CONSTRAINT ticket_deadlines_outcome_check
        CHECK (outcome IN ('met', 'missed', 'neither')),
    -- As before, and one that ended while stopped is not missed.
    DROP CONSTRAINT ticket_deadlines_missed_when_late,
    ADD CONSTRAINT ticket_deadlines_missed_when_late
        CHECK ((outcome = 'missed') = (due_at IS NOT NULL AND ended_at > due_at));

-- Until now the deadlines of a ticket closed without being resolved, or without a reply, were left
-- as if they had not ended, and judged whenever they were read, by when the ticket was closed: since
-- then it is its turn. They end as they read.
UPDATE ticket_deadlines d
SET ended_at = t.turn_since,
    outcome = CASE WHEN t.turn_since > d.due_at THEN 'missed' ELSE 'neither' END
FROM tickets t
WHERE t.id = d.ticket_id AND t.state = 'closed' AND d.ended_at IS NULL;

-- The solution deadline of a ticket that waits now keeps its due instant, as only the core counts
-- how much of its time was left: it runs until the ticket next changes state, as it did until now,
-- and stops the next time the ticket waits. One met on a ticket reopened since stays met until then.
