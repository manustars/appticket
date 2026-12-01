# Dumps of the Compose install

The service `dumps-schedule` dumps the help desk's database with `pg_dump` every day at
`HD_DUMPS_TIME` (`.env`, a time in UTC, `02:30` when not set), in PostgreSQL's custom format,
compressed, to the volume `dumps`, and keeps the latest `HD_DUMPS_KEEP` (7 when not set). It is on
with the profile `db`, whose database has no other backup, and turned on beside an existing
database by adding the profile `dumps` to `COMPOSE_PROFILES`. The format, the names and the
temporary name are those of the chart's dumps
([docs/kubernetes.md](../../docs/kubernetes.md#database-dumps)), whose schedule is a cron
expression instead. [Installing with Compose](../../docs/compose.md) says when to take one, in an
upgrade and before moving to Kubernetes.

Each dump is named after the time it was taken, in UTC, such as `hd-20261125T023000Z.dump`. It is
written under a temporary name (`.partial`) and renamed when complete, so an interrupted dump
never counts as one and never takes the place of an older dump; the next dump removes what it
left. One dump runs at a time: one asked for while another runs waits for it. A dump that fails
leaves the older ones and is in the log of `dumps-schedule` (`docker compose logs
dumps-schedule`), and the schedule goes on. A dump under way when `dumps-schedule` is stopped has
a minute to end; the one-shot dump and the restore below stop at once.

The volume `dumps` stays on `docker compose down`, and goes with `docker compose down -v`, which
removes the database's volume too. It is on the same disk as the database: copy the dumps off the
host as well.

## Taking one now

```sh
docker compose run --rm dumps
```

It says `dumped hd-20261125T093012Z.dump; kept:`, then lists the volume. With the profile `db` it
starts the bundled PostgreSQL first when it is not running.

## Listing them and copying them off the host

```sh
docker compose run --rm dumps ls -l /dumps
docker compose run --rm -T dumps cat /dumps/hd-20261125T023000Z.dump > hd-20261125T023000Z.dump
```

`-T` gives the dump through as it is, without a terminal in between.

## How the dumps reach the database

As the core does: the host, port, name and user of `HD_DATABASE_*`, and the password of
`secrets/db_password`, read when a dump starts and given to `pg_dump` alone, never in the
container's environment. With the profile `db`, that is the bundled PostgreSQL, without TLS
(`HD_DATABASE_SSLMODE=disable`).

An existing database is reached with `HD_DATABASE_SSLMODE`, `verify-full` when not set
([TLS](../../docs/external-database.md#tls)). The dumps' image holds no certificate authority,
though, while the core trusts the public ones. With the certificate of the database's authority
named in `.env` (`HD_DATABASE_CA`, as
[docs/compose.md](../../docs/compose.md#with-an-existing-database) gives it), the dumps verify
the server's certificate against that authority alone, as the mode says. Without it, for
`verify-full` and `verify-ca`, the dumps require TLS without verifying the server's certificate
(`sslmode=require`), and say so in a warning at each dump; to have them verify a certificate from
a public authority, name that authority's certificate. A weaker mode is used as it is.

`pg_dump` must be at least as new as the server: the image is PostgreSQL 18, that of the profile
`db`. For an existing database of a later major version, set `HD_DUMPS_IMAGE_TAG` in `.env` to a
tag of `docker.io/library/postgres` of that version or newer.

## Restoring into a fresh install

A fresh install, with the profile `db`, takes a dump before its core first starts. When it starts,
the core applies its migrations to an empty database; restored first, the database has the
dump's tables and migrations, and the core applies only those of a newer version. Use the version
of the help desk that took the dump, or a newer one.

In the new install's directory, with its `.env` set up for the profile `db` and the dump copied
there:

```sh
chmod 700 secrets
docker compose run --rm db-password
docker compose run --rm -T dumps restore < hd-20261125T023000Z.dump
docker compose up -d
```

The third command starts the bundled PostgreSQL alone, which creates its database with the new
password, and restores the dump into it; it ends with `restored`. The agents sign in with the
passwords they had.

`pg_restore` replaces what the dump holds (`--clean --if-exists`), in one transaction: a restore
that fails changes nothing, and says why. The objects restored belong to `HD_DATABASE_USER`
(`--no-owner --no-privileges`), so the old install's user may have had another name. If the core
of the new install has already started, start over with its database removed before restoring,
and its dumps kept: `docker compose down`, then `docker volume rm hd_db-data` (the volume of the
database, named after the project `hd`, or the `COMPOSE_PROJECT_NAME` of `.env`; with Podman,
`podman volume rm`), then, only once it is removed, the last two commands.
`docker compose down -v` would remove the volume `dumps` too, and on the host of the old install,
whose project is `hd` as well, the old install's dumps with it.

## Restoring into an existing database

Without the profile `db`, the restore goes into the existing database that `.env` names, reached
as the dumps reach it (above), and that database is to be empty. `pg_restore --clean --if-exists`
replaces what the dump holds and leaves the rest: restored into the database a newer version ran
on, it would leave the tables and types of that version's migrations beside the dump's, which
the next upgrade would trip on. A database the DBA has just created is empty; one the help desk
has run on is to be dropped and created again first, with the install stopped, since the core's
and the dumps' connections keep it from being dropped:

```sh
docker compose down
```

Then the DBA runs, with the names of
[What the DBA creates](../../docs/external-database.md#what-the-dba-creates) (`helpdesk` here),
as a superuser (such as `postgres`) or as the role with `CREATEROLE` and `CREATEDB` that created
the core's user there: another role that is not a superuser may not give itself the core's user
(`permission denied to grant role`), which the first line does.

```sql
GRANT helpdesk TO CURRENT_USER;  -- so that a DBA who is not a superuser can drop it and give it
DROP DATABASE helpdesk;
CREATE DATABASE helpdesk OWNER helpdesk ENCODING 'UTF8' TEMPLATE template0;
REVOKE ALL ON DATABASE helpdesk FROM PUBLIC;
REVOKE helpdesk FROM CURRENT_USER;
```

Dropping the database also drops what was set on the database rather than in it, such as a grant
of it to another role (`GRANT CONNECT ON DATABASE helpdesk TO …`) or its settings (`ALTER
DATABASE helpdesk SET …`): the DBA sets them again afterwards.

And in the install's directory, with the dump there:

```sh
docker compose run --rm -T dumps restore < hd-20261125T023000Z.dump
docker compose up -d
```

The restore ends with `restored`, and starts nothing else; the core then starts on the restored
database, with the password of `secrets/db_password` as before, and applies the migrations of a
newer version, if it is one. The agents sign in with the passwords they had.
