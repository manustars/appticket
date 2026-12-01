# appticket

> Provisional name.

A help desk that turns incoming e-mail into tickets, with an optional AI add-on that reads each mail
and proposes what to do with it. Extra features ship as add-ons: separate programs that the core
switches on and off.

**Status:** early development, installable. Each
[release](https://github.com/manustars/appticket/releases) publishes the container images, the
Helm chart and an archive for Compose; the
[latest release](https://github.com/manustars/appticket/releases/latest) is the one to install,
and its notes say what an upgrade to it needs.

## Installing

[Deploying the help desk](docs/deploy.md) is where to start: it describes what a release
publishes and what to do once the help desk runs, and leads to the two ways to install it,
[on Kubernetes](docs/kubernetes.md) with the Helm chart and [with Compose](docs/compose.md) on a
single host. Once it runs, [Importing customers, sites, requesters and assets](docs/importing.md)
brings its customers in from CSV files. The guides on `main` may describe what no release has
yet: read them as the version you install has them, at its tag,
`https://github.com/manustars/appticket/tree/v<version>/docs`, which a release's page links and
the [tags](https://github.com/manustars/appticket/tags) list.
The Kubernetes and Compose guides are there from 0.4.0; earlier versions have only
`docs/deploy.md`.

## License

- Core and add-ons: [GNU AGPL-3.0](LICENSE).
- SDK (`sdk/`): [Apache-2.0](sdk/LICENSE), so add-ons built with it can use any license.
