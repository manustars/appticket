-- Figures per agent, the statistics that single out an agent, are off until the help desk turns
-- them on (docs/domain-rules.md, "Statistics"; ADR 0021).

-- The record of each time they were turned on or off, with who did it and when. Its last row says
-- whether they are on now, so that the two never disagree; with no row, as in a new installation
-- and after the upgrade, nobody ever turned them on, and they are off.
CREATE TABLE figures_per_agent_switches (
    -- The order they were made in, which the core gives by making them one at a time.
    place      bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    turned_on  boolean NOT NULL,
    -- By the core's clock.
    at         timestamptz NOT NULL,
    agent_id   uuid NOT NULL REFERENCES agents (id)
);

-- The help desk shows with it that turning them on was a decision, and whose: nobody changes or
-- deletes it.
CREATE FUNCTION figures_per_agent_switches_are_kept() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'the record of figures per agent is never changed or deleted'
        USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER figures_per_agent_switches_never_changed
    BEFORE UPDATE OR DELETE ON figures_per_agent_switches
    FOR EACH ROW EXECUTE FUNCTION figures_per_agent_switches_are_kept();

CREATE TRIGGER figures_per_agent_switches_not_truncated
    BEFORE TRUNCATE ON figures_per_agent_switches
    FOR EACH STATEMENT EXECUTE FUNCTION figures_per_agent_switches_are_kept();
