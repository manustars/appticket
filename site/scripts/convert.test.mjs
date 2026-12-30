import assert from 'node:assert/strict'
import { test } from 'node:test'
import { convertLink, convertPage } from './convert.mjs'

const site = {
  pages: [
    { file: 'docs/README.md', slug: '' },
    { file: 'docs/deploy.md', slug: 'deploy' },
    { file: 'GLOSSARY.md', slug: 'glossary' },
  ],
  base: '/base',
  repository: 'https://example.com/repository',
  ref: 'v1.2.3',
  isDirectory: (path) => path === 'docs/adr',
}
const link = (target) => convertLink(target, 'docs/guide/inbox.md', site)

test('a link to a file of the site leads to its page', () => {
  assert.equal(link('../deploy.md'), '/base/deploy/')
  assert.equal(link('../deploy.md#first-steps'), '/base/deploy/#first-steps')
  assert.equal(link('../../GLOSSARY.md#work'), '/base/glossary/#work')
  assert.equal(link('../README.md'), '/base/')
})

test('a link to any other file leads to the repository, at the version of the site', () => {
  assert.equal(link('../domain-rules.md#tickets'), 'https://example.com/repository/blob/v1.2.3/docs/domain-rules.md#tickets')
  assert.equal(link('../adr/'), 'https://example.com/repository/tree/v1.2.3/docs/adr')
})

test('a link to no file says which page has it', () => {
  const isDirectory = () => { throw new Error('ENOENT') }
  assert.throws(() => convertLink('gone.md', 'docs/guide/inbox.md', { ...site, isDirectory }), /docs\/guide\/inbox\.md links to gone\.md/)
})

test('an address and an anchor of the same page stay as they are', () => {
  for (const target of ['https://example.com/a.md', 'mailto:a@example.com', '#here']) assert.equal(link(target), target)
})

test('the first heading becomes the title, and is not repeated', () => {
  const page = convertPage('# The `hd` "command"\r\n\r\nText.\r\n', { file: 'docs/deploy.md' }, site)
  assert.equal(page, '---\ntitle: "The hd \\"command\\""\n---\n\nText.\n')
})

test('a page can have a title of its own, and needs a heading in any case', () => {
  assert.match(convertPage('# Name\n\nText.\n', { file: 'GLOSSARY.md', title: 'Glossary' }, site), /title: "Glossary"/)
  assert.throws(() => convertPage('Text.\n', { file: 'GLOSSARY.md' }, site), /GLOSSARY\.md/)
})

test('code is left alone, and code in the text of a link does not hide the link', () => {
  const code = '```md\n[a](deploy.md)\n```\n\n  ~~~\n  [a](deploy.md)\n  ~~~\n\nSee `[a](deploy.md)`.\n'
  assert.ok(convertPage(`# T\n\n${code}`, { file: 'docs/x.md' }, site).endsWith(code))
  assert.match(convertPage('# T\n\n[`deploy.md`\nand](deploy.md)\n', { file: 'docs/x.md' }, site), /and\]\(\/base\/deploy\/\)/)
})
