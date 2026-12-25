-- Which SLA each customer has, and its own standard values (docs/domain-rules.md, "SLAs";
-- ADR 0019). Every customer there is starts on the default, and so does every one added later; as
-- no SLA exists until the help desk makes one, nothing changes for them.
ALTER TABLE customers
    -- The default, whichever SLA that is at the time; the SLA `sla_id`; or none.
    ADD COLUMN sla_choice text NOT NULL DEFAULT 'default'
        CHECK (sla_choice IN ('default', 'named', 'none')),
    -- The SLA chosen by name. It is not retired when it is chosen, which the core sees to, and
    -- stays the customer's if it is retired afterwards.
    ADD COLUMN sla_id uuid REFERENCES slas (id),
    -- The customer's own share of deadlines to respect and threshold for at risk, in hundredths,
    -- in place of the installation's (installation_settings); null for the installation's.
    ADD COLUMN deadlines_to_respect_percent smallint
        CHECK (deadlines_to_respect_percent BETWEEN 1 AND 100),
    ADD COLUMN at_risk_below_percent smallint
        CHECK (at_risk_below_percent BETWEEN 0 AND 100),
    ADD CONSTRAINT customers_sla_named CHECK ((sla_choice = 'named') = (sla_id IS NOT NULL));
