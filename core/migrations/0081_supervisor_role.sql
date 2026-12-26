-- The figures of other agents can be seen by whoever has a permission for it, and a ready-made role
-- holds it (docs/domain-rules.md, "Agents, roles and permissions"; ADR 0021).

-- No role there before the upgrade gets the permission, the default one included, while the
-- Administrator, which stores none, allows it as it allows every other.
ALTER TABLE roles
    DROP CONSTRAINT roles_permissions_check,
    ADD CONSTRAINT roles_permissions_check CHECK (permissions <@ ARRAY[
        'tickets.work', 'tickets.reply', 'tickets.open', 'tickets.assign', 'tickets.move',
        'inbox.triage', 'customers.manage', 'catalog.manage', 'topics.manage', 'slas.manage',
        'agents.manage', 'roles.manage', 'addons.manage', 'mail.view', 'assets.remote_control',
        'agents.view_figures'
    ]::text[]);

-- What the ready-made Agent role starts with (migration 0012), written out because the help desk
-- may have changed, renamed or removed that role since. Where a role has this name already, in
-- whatever case, it stays as it is and none is made.
INSERT INTO roles (id, name, permissions) VALUES (gen_random_uuid(), 'Supervisor',
    ARRAY['tickets.work', 'tickets.reply', 'tickets.open', 'tickets.assign', 'tickets.move',
          'inbox.triage', 'agents.view_figures'])
ON CONFLICT (lower(name)) DO NOTHING;
