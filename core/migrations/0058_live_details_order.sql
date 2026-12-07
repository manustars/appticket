-- The order of add-ons for live details (docs/domain-rules.md, "Add-ons"; ADR 0018): when two
-- add-ons of an asset give the same standard measure, agents read the value of the one that comes
-- first. The add-ons in the order the help desk set; one it does not name, such as one registered
-- since, comes after them in the order of registration, so that an installation that never sets
-- it keeps the order of registration.
ALTER TABLE installation_settings
    ADD COLUMN live_details_order text[] NOT NULL DEFAULT '{}';
