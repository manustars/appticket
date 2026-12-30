# Documentation

For whoever uses the help desk:

- [The guide for agents and administrators](guide/README.md): the inbox, tickets, customers and
  assets, SLAs, statistics, and the administration.
- [Glossary](../GLOSSARY.md): the words the product and these pages use.

For whoever installs and runs it:

- [Deploying the help desk](deploy.md) is where to start: what a release publishes, the first
  steps, mail, sessions, the portal, identity providers and the add-ons.
- [Installing on Kubernetes](kubernetes.md) or [with Compose](compose.md), and
  [on a PostgreSQL database of your own](external-database.md).
- [Importing customers, sites, requesters and assets](importing.md) from CSV files.
- [Upgrading](upgrading.md): what changes with each version, also for scripts that use the API.

For whoever adds to it:

- The add-ons: [the Assistant](../addons/assistant/README.md),
  [Zabbix](../addons/zabbix/README.md) and [MeshCentral](../addons/meshcentral/README.md).
- [The add-on contract](../sdk/README.md), and [the Rust SDK](../sdk/rust/README.md).
- [Local development](development.md), [the domain rules](domain-rules.md) and
  [the decision records](adr/).
