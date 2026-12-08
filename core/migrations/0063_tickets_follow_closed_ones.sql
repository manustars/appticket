-- A message on a closed ticket, received by e-mail or written in the portal, opens a new ticket,
-- which follows the closed one (docs/domain-rules.md, "Tickets" and "Portal"): agents see which,
-- the closed ticket itself staying as it was. Written once, as the ticket is opened, and never
-- after. Tickets opened any other way, and every ticket there before the upgrade, follow none.
ALTER TABLE tickets ADD COLUMN follows_id uuid REFERENCES tickets (id);
