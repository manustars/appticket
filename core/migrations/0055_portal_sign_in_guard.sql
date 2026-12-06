-- The portal recognises the person asking for a sign-in link as an incoming message's sender is
-- (docs/domain-rules.md, "Portal"; ADR 0017): an address of nobody whose domain is registered on
-- a customer gets a link too, and becomes a requester of that customer only when the link is
-- followed. Agents see when a requester last signed in to the portal.

-- A link sent to an address of nobody has no requester until it is followed.
ALTER TABLE portal_sign_in_links ALTER COLUMN requester_id DROP NOT NULL;

-- A new link voids the ones sent before to its address.
CREATE INDEX portal_sign_in_links_address ON portal_sign_in_links (address);

-- When the requester last signed in to the portal; empty while they never have.
ALTER TABLE requesters ADD COLUMN portal_signed_in_at timestamptz;
