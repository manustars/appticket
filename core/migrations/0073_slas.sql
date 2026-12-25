-- SLAs and what the installation says for all of them (docs/domain-rules.md, "SLAs"; ADR 0019):
-- the SLAs the help desk makes, each kept as versions that never change, the installation's
-- country and time zone, and its two standard values. No SLA is made here: after the upgrade none
-- exists, and nothing changes for a help desk until it makes its first.

-- Managing SLAs is a permission of its own. No role is changed: the roles there before the
-- upgrade, the default one included, do not get it, while the Administrator, which stores none,
-- allows it as it allows every other.
ALTER TABLE roles
    DROP CONSTRAINT roles_permissions_check,
    ADD CONSTRAINT roles_permissions_check CHECK (permissions <@ ARRAY[
        'tickets.work', 'tickets.reply', 'tickets.open', 'tickets.assign', 'tickets.move',
        'inbox.triage', 'customers.manage', 'catalog.manage', 'topics.manage', 'slas.manage',
        'agents.manage', 'roles.manage', 'addons.manage', 'mail.view', 'assets.remote_control'
    ]::text[]);

ALTER TABLE installation_settings
    -- The country whose national holidays the product computes, by its ISO 3166-1 code: one of
    -- the list the product knows, only Italy for now.
    ADD COLUMN country text NOT NULL DEFAULT 'IT' CHECK (country IN ('IT')),
    -- The one time zone of the installation, by its name in the IANA time-zone database. The core
    -- checks the name against the database built into it before it writes one.
    ADD COLUMN time_zone text NOT NULL DEFAULT 'Europe/Rome' CHECK (time_zone ~ '^\S+$'),
    -- The share of deadlines the help desk means to respect, in hundredths.
    ADD COLUMN deadlines_to_respect_percent smallint NOT NULL DEFAULT 90
        CHECK (deadlines_to_respect_percent BETWEEN 1 AND 100),
    -- A ticket is at risk when less than this share of a deadline's time is left, in hundredths.
    ADD COLUMN at_risk_below_percent smallint NOT NULL DEFAULT 25
        CHECK (at_risk_below_percent BETWEEN 0 AND 100);

CREATE TABLE slas (
    id          uuid PRIMARY KEY,
    -- Trimmed, on one line, at most 100 characters.
    name        text NOT NULL CHECK (
        name ~ '^\S(.*\S)?$'
        AND name !~ '[[:cntrl:]\u2028\u2029]'
        AND char_length(name) <= 100
    ),
    is_default  boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL,
    -- A retired SLA stays on the tickets that have it and is chosen for no customer.
    retired_at  timestamptz,
    CONSTRAINT slas_default_not_retired CHECK (NOT is_default OR retired_at IS NULL)
);

-- A name is of one SLA among those not retired, ignoring case.
CREATE UNIQUE INDEX slas_name_among_not_retired ON slas (lower(name)) WHERE retired_at IS NULL;
-- At most one SLA is the default.
CREATE UNIQUE INDEX slas_one_default ON slas (is_default) WHERE is_default;

-- While any SLA exists, one that is not retired is the default: checked when the change ends,
-- so that the default can pass from one SLA to another within it. The core makes every
-- change of the SLAs take its turn (core/src/advisory_locks.rs), which is what holds the rule
-- between two changes made at the same moment; this is what holds it within one.
CREATE FUNCTION slas_have_a_default() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM slas)
       AND NOT EXISTS (SELECT 1 FROM slas WHERE is_default) THEN
        RAISE EXCEPTION 'while an SLA exists, one is the default'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'slas_have_a_default';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER slas_have_a_default
    AFTER INSERT OR UPDATE ON slas
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION slas_have_a_default();

-- SLAs are retired, never deleted, and what a version says is never changed: an edit is a new
-- version. The database refuses the deletion of an SLA, and the update and deletion of a version
-- and of each row of its hours and times, and emptying any of these tables. It does not refuse a
-- row added to the hours or times of a version already made: a day without hours and a priority
-- without times are rows that are not there, and nothing in a row says whether it was written
-- with its version or after it. That is left to the core, which writes all of a version in the
-- change that makes it and nothing of it afterwards.
CREATE FUNCTION slas_are_kept() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'SLAs are retired, not deleted, and their versions are never changed'
        USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER slas_not_deleted
    BEFORE DELETE ON slas
    FOR EACH ROW EXECUTE FUNCTION slas_are_kept();

-- What an SLA says, as it read from `created_at` until its next version: the one with the highest
-- number is the SLA as it reads now.
CREATE TABLE sla_versions (
    id                        uuid PRIMARY KEY,
    sla_id                    uuid NOT NULL REFERENCES slas (id),
    -- From 1, in the order the versions of the SLA were made in.
    number                    integer NOT NULL CHECK (number >= 1),
    created_at                timestamptz NOT NULL,
    -- Whether the national holidays of the installation's country are closed days.
    national_holidays_closed  boolean NOT NULL,
    -- The other closed days, listed by hand.
    closed_days               date[] NOT NULL DEFAULT '{}'
        CHECK (array_position(closed_days, NULL) IS NULL),
    UNIQUE (sla_id, number)
);

-- The coverage of a version: the hours of each day of the week that has any, one interval a day.
CREATE TABLE sla_version_hours (
    version_id  uuid NOT NULL REFERENCES sla_versions (id),
    -- From 1, Monday, to 7, Sunday.
    weekday     smallint NOT NULL CHECK (weekday BETWEEN 1 AND 7),
    opens       time NOT NULL,
    -- 00:00 is the end of the day, so that a day can be covered up to midnight, or whole.
    closes      time NOT NULL,
    PRIMARY KEY (version_id, weekday),
    CHECK (closes > opens OR closes = '00:00')
);

-- The times a version gives a priority: each a number with its unit, or none, and whether the
-- priority counts at all hours of every day, closed days included.
CREATE TABLE sla_version_times (
    version_id             uuid NOT NULL REFERENCES sla_versions (id),
    priority               text NOT NULL CHECK (priority IN ('low', 'normal', 'high', 'urgent')),
    first_response_amount  integer CHECK (first_response_amount >= 1),
    first_response_unit    text CHECK (first_response_unit IN ('minutes', 'hours', 'working_days')),
    solution_amount        integer CHECK (solution_amount >= 1),
    solution_unit          text CHECK (solution_unit IN ('minutes', 'hours', 'working_days')),
    at_all_hours           boolean NOT NULL,
    PRIMARY KEY (version_id, priority),
    CHECK ((first_response_amount IS NULL) = (first_response_unit IS NULL)),
    CHECK ((solution_amount IS NULL) = (solution_unit IS NULL))
);

CREATE TRIGGER sla_versions_never_changed
    BEFORE UPDATE OR DELETE ON sla_versions
    FOR EACH ROW EXECUTE FUNCTION slas_are_kept();

CREATE TRIGGER sla_version_hours_never_changed
    BEFORE UPDATE OR DELETE ON sla_version_hours
    FOR EACH ROW EXECUTE FUNCTION slas_are_kept();

CREATE TRIGGER sla_version_times_never_changed
    BEFORE UPDATE OR DELETE ON sla_version_times
    FOR EACH ROW EXECUTE FUNCTION slas_are_kept();

CREATE TRIGGER slas_not_truncated
    BEFORE TRUNCATE ON slas
    FOR EACH STATEMENT EXECUTE FUNCTION slas_are_kept();

CREATE TRIGGER sla_versions_not_truncated
    BEFORE TRUNCATE ON sla_versions
    FOR EACH STATEMENT EXECUTE FUNCTION slas_are_kept();

CREATE TRIGGER sla_version_hours_not_truncated
    BEFORE TRUNCATE ON sla_version_hours
    FOR EACH STATEMENT EXECUTE FUNCTION slas_are_kept();

CREATE TRIGGER sla_version_times_not_truncated
    BEFORE TRUNCATE ON sla_version_times
    FOR EACH STATEMENT EXECUTE FUNCTION slas_are_kept();
