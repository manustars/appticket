-- The deadline of a ticket's first response beside that of its solution (docs/domain-rules.md,
-- "SLAs"; ADR 0019). The tickets there are get none: a deadline is given as a ticket is opened, and
-- only the core counts when it is due.
ALTER TABLE ticket_deadlines DROP CONSTRAINT ticket_deadlines_kind_check;
ALTER TABLE ticket_deadlines ADD CONSTRAINT ticket_deadlines_kind_check
    CHECK (kind IN ('first_response', 'solution'));
