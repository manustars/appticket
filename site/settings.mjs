// What the site is called, where it is and which pages it has: the one place that says so.

/** The product's name, provisional. */
export const name = 'appticket'

/** Where the site is published, as HD_DOCS_URL says, which the UI is built with too (web/vite.config.ts). */
const url = new URL(process.env.HD_DOCS_URL || 'https://manustars.github.io/appticket/')
export const origin = url.origin
/** The path the site is under, without a slash at its end; empty at the top of a domain. */
export const base = url.pathname.replace(/\/+$/, '')

/** The repository, which links to files that are not in the site lead to. */
export const repository = process.env.HD_DOCS_REPOSITORY || 'https://github.com/manustars/appticket'

/**
 * The version the site describes, such as 1.2.3, whose tag its files are taken from; without
 * HD_DOCS_VERSION, the branch main, which may describe what no release has yet.
 */
export const version = process.env.HD_DOCS_VERSION || null

/**
 * The repository's Markdown files the site has, each with the address of its page (the start page's
 * is empty), grouped as the sidebar shows them. `title` replaces the file's first heading.
 */
export const groups = [
  {
    label: 'Using the help desk',
    pages: [
      { file: 'docs/guide/README.md', slug: 'guide' },
      { file: 'docs/guide/inbox.md', slug: 'guide/inbox' },
      { file: 'docs/guide/tickets.md', slug: 'guide/tickets' },
      { file: 'docs/guide/customers-and-assets.md', slug: 'guide/customers-and-assets' },
      { file: 'docs/guide/slas.md', slug: 'guide/slas' },
      { file: 'docs/guide/statistics.md', slug: 'guide/statistics' },
      { file: 'docs/guide/administration.md', slug: 'guide/administration' },
    ],
  },
  {
    label: 'Installing and running it',
    pages: [
      { file: 'docs/deploy.md', slug: 'deploy' },
      { file: 'docs/kubernetes.md', slug: 'kubernetes' },
      { file: 'docs/compose.md', slug: 'compose' },
      { file: 'deploy/compose/reverse-proxy.md', slug: 'compose/reverse-proxy' },
      { file: 'deploy/compose/secrets/README.md', slug: 'compose/secrets' },
      { file: 'deploy/compose/dumps.md', slug: 'compose/dumps' },
      { file: 'docs/external-database.md', slug: 'external-database' },
      { file: 'docs/importing.md', slug: 'importing' },
      { file: 'docs/upgrading.md', slug: 'upgrading' },
    ],
  },
  {
    label: 'Add-ons',
    pages: [
      { file: 'addons/assistant/README.md', slug: 'addons/assistant' },
      { file: 'addons/zabbix/README.md', slug: 'addons/zabbix' },
      { file: 'addons/meshcentral/README.md', slug: 'addons/meshcentral' },
      { file: 'sdk/README.md', slug: 'sdk' },
      { file: 'sdk/rust/README.md', slug: 'sdk/rust' },
    ],
  },
  {
    label: 'Reference',
    pages: [{ file: 'GLOSSARY.md', slug: 'glossary', title: 'Glossary' }],
  },
]

export const pages = [{ file: 'docs/README.md', slug: '' }, ...groups.flatMap((group) => group.pages)]
