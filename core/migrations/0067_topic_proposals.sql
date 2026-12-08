-- Add-ons may also propose the topic of a ticket that has none (docs/domain-rules.md, "Topics").
ALTER TABLE proposals DROP CONSTRAINT proposals_kind_check;
ALTER TABLE proposals ADD CONSTRAINT proposals_kind_check
    CHECK (kind IN ('triage', 'priority', 'assets', 'services', 'reply', 'topic'));
