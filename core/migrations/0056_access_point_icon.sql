-- The access point icon (docs/domain-rules.md, "Customers, assets and services"), for the help
-- desks that track wireless access points as a kind of their own. The set stays fixed; every kind
-- keeps the icon it had.
ALTER TABLE asset_kinds
    DROP CONSTRAINT asset_kinds_icon_check,
    ADD CONSTRAINT asset_kinds_icon_check CHECK (icon IN (
        'workstation', 'laptop', 'server', 'firewall', 'switch', 'access_point', 'nas', 'printer',
        'phone', 'application', 'licence', 'generic'));
