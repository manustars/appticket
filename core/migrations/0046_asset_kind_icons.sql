-- The icon of each asset kind (docs/domain-rules.md, "Customers, assets and services"), from a
-- fixed set the UI draws, chosen by those who manage the catalog. The kinds there were before get
-- the generic one, as every new kind does until one is chosen.
ALTER TABLE asset_kinds
    ADD COLUMN icon text NOT NULL DEFAULT 'generic' CHECK (icon IN (
        'workstation', 'laptop', 'server', 'firewall', 'switch', 'nas', 'printer', 'phone',
        'application', 'licence', 'generic'));
