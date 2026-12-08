-- Requests for links to sign in to the portal are counted apart from agents' failed sign-ins
-- (docs/domain-rules.md, "Portal"; ADR 0017), with the same settings: link requests count only
-- against link requests, failed password sign-ins only against failed password sign-ins, each per
-- account and per address. Sharing the counts let requesters hold agents back, and the reverse.

-- What a row counts: a failed password sign-in of an agent (or one whose password is still being
-- checked), or a request for a link to sign in to the portal. The rows there now, whichever they
-- were, stay agents' failed sign-ins until they leave the window: counts under way at the upgrade
-- are kept for agents, and requests for links start counting afresh. The default stays so that a
-- core of the previous version, still serving while a new one starts or after going back to it,
-- keeps counting as it did.
ALTER TABLE sign_in_failures ADD COLUMN counted_as text NOT NULL DEFAULT 'password'
    CHECK (counted_as IN ('password', 'link_request'));

DROP INDEX sign_in_failures_account;
DROP INDEX sign_in_failures_address;
CREATE INDEX sign_in_failures_account ON sign_in_failures (counted_as, account, failed_at);
CREATE INDEX sign_in_failures_address ON sign_in_failures (counted_as, address, failed_at);
