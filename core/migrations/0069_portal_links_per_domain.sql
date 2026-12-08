-- Links to sign in to the portal sent to addresses of a registered domain that lead to no
-- requester yet are limited per domain (docs/domain-rules.md, "Portal"; ADR 0017): whoever asks
-- for links to many made-up addresses of one domain, from many network addresses, fills the
-- customer's mailbox with at most HD_SIGN_IN_LINKS_PER_DOMAIN of them within the window of
-- HD_SIGN_IN_WINDOW_SECONDS. Links to a requester's addresses are never counted here.

-- One row per such link sent, kept while it is within the window: a link sent at the limit is not
-- sent and leaves no row. The rows of a domain older than the window are deleted when a link to an
-- address of that domain is next looked at, so a domain keeps at most the limit's rows. A core of
-- the previous version does not read the table.
CREATE TABLE portal_links_by_domain (
    -- The address's domain, as the address was asked for: trimmed and in lower case.
    domain   text NOT NULL CHECK (domain <> ''),
    sent_at  timestamptz NOT NULL
);

CREATE INDEX portal_links_by_domain_domain ON portal_links_by_domain (domain, sent_at);
