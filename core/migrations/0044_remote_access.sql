-- Remote access (docs/domain-rules.md, "Add-ons"; ADR 0014): opening it needs a permission of the
-- role, controlling assets remotely, and every remote session and refused attempt is recorded.

-- No role is changed: the roles there before the upgrade, the default one included, do not get the
-- new permission, while the Administrator, which stores none, allows it as it allows every other.
ALTER TABLE roles
    DROP CONSTRAINT roles_permissions_check,
    ADD CONSTRAINT roles_permissions_check CHECK (permissions <@ ARRAY[
        'tickets.work', 'tickets.reply', 'tickets.open', 'tickets.assign', 'tickets.move',
        'inbox.triage', 'customers.manage', 'catalog.manage', 'agents.manage', 'roles.manage',
        'addons.manage', 'mail.view', 'assets.remote_control'
    ]::text[]);
