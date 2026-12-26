-- The SLA each ticket took as it was opened, and its deadline (docs/domain-rules.md, "SLAs";
-- ADR 0019). The tickets there are stay without either: no SLA was theirs when they were opened.
ALTER TABLE tickets
    -- The version of its customer's SLA the ticket took, which is how it keeps the SLA as it read
    -- then; none when the customer had no SLA, and never one on a ticket an add-on opened.
    ADD COLUMN sla_version_id uuid REFERENCES sla_versions (id),
    ADD CONSTRAINT tickets_from_an_addon_have_no_sla
        CHECK (origin <> 'addon' OR sla_version_id IS NULL);

-- One row for each deadline a ticket has.
CREATE TABLE ticket_deadlines (
    id               bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    ticket_id        uuid NOT NULL REFERENCES tickets (id),
    kind             text NOT NULL CHECK (kind IN ('solution')),
    -- What its time counts from: the ticket's opening.
    started_at       timestamptz NOT NULL,
    -- The working time it was given, and whether that counts at all hours or in the coverage: as
    -- the ticket's version of the SLA said for the priority the ticket had then, which can change.
    working_seconds  bigint NOT NULL CHECK (working_seconds > 0),
    at_all_hours     boolean NOT NULL,
    -- When that time is used up, worked out as the deadline started and not again.
    due_at           timestamptz NOT NULL CHECK (due_at > started_at),
    -- When the ticket was resolved, and whether in time; both empty until then.
    ended_at         timestamptz,
    outcome          text CHECK (outcome IN ('met', 'missed')),
    CONSTRAINT ticket_deadlines_end_with_an_outcome
        CHECK ((ended_at IS NULL) = (outcome IS NULL)),
    CONSTRAINT ticket_deadlines_missed_when_late
        CHECK ((outcome = 'missed') = (ended_at > due_at))
);

CREATE INDEX ticket_deadlines_of_a_ticket ON ticket_deadlines (ticket_id);
-- A ticket has at most one deadline of a kind that has not ended.
CREATE UNIQUE INDEX ticket_deadlines_one_running ON ticket_deadlines (ticket_id, kind)
    WHERE ended_at IS NULL;

-- A deadline that was missed stays missed, whatever happens to the ticket afterwards.
CREATE FUNCTION missed_deadlines_stay_missed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a missed deadline stays missed'
        USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER missed_deadlines_stay_missed
    BEFORE UPDATE OR DELETE ON ticket_deadlines
    FOR EACH ROW WHEN (OLD.outcome = 'missed')
    EXECUTE FUNCTION missed_deadlines_stay_missed();

CREATE TRIGGER ticket_deadlines_not_truncated
    BEFORE TRUNCATE ON ticket_deadlines
    FOR EACH STATEMENT EXECUTE FUNCTION missed_deadlines_stay_missed();
