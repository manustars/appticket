// Turns a Markdown file of the repository into a page of the site: its first heading becomes the
// title Starlight wants in the front matter, and its links to other files become links to their
// pages or, for files the site does not have, to the repository.
import { posix } from 'node:path'

/** The text in pieces, those that are code (blocks and spans) apart from the rest. */
function* pieces(text) {
  const code = /^( *)(`{3,}|~{3,})[^\n]*\n[\s\S]*?^ *\2[`~]* *$|(`+)(?!`)(?:(?!\n\s*\n)[\s\S])*?(?<!`)\3(?!`)/gm
  let from = 0
  for (const found of text.matchAll(code)) {
    yield { code: false, text: text.slice(from, found.index) }
    yield { code: true, text: found[0] }
    from = found.index + found[0].length
  }
  yield { code: false, text: text.slice(from) }
}

/**
 * @param target a link's target, as the file writes it
 * @param file the file's path from the repository's root
 * @param site `pages`, `base`, `repository`, `ref` (the tag or branch) and `isDirectory`, which
 *   tells of a path of the repository whether it is a directory and throws when there is no such path
 */
export function convertLink(target, file, site) {
  if (/^[a-z][a-z0-9+.-]*:/i.test(target) || target.startsWith('#')) return target
  const [path, anchor] = target.split('#')
  const found = path.startsWith('/') ? path.slice(1) : posix.join(posix.dirname(file), path)
  const to = found.replace(/\/$/, '')
  const hash = anchor ? `#${anchor}` : ''
  const page = site.pages.find((each) => each.file === to)
  if (page) return `${site.base}/${page.slug && `${page.slug}/`}${hash}`
  let directory
  try {
    directory = site.isDirectory(to)
  } catch (cause) {
    throw new Error(`${file} links to ${target}, which is not in the repository`, { cause })
  }
  return `${site.repository}/${directory ? 'tree' : 'blob'}/${site.ref}/${to}${hash}`
}

export function convertPage(text, page, site) {
  const lines = text.replaceAll('\r\n', '\n')
  const heading = /^# +(.+?) *\n+/.exec(lines)
  if (!heading) throw new Error(`${page.file} does not start with a heading, which gives its page a title`)
  const body = [...pieces(lines.slice(heading[0].length))]
    .map((piece) => piece.code ? piece.text
      : piece.text.replace(/\]\(([^)\s]+)\)/g, (_, target) => `](${convertLink(target, page.file, site)})`))
    .join('')
  // A JSON string is a YAML one too. Code in a title is written plain: the title is no Markdown.
  const title = page.title ?? heading[1].replaceAll('`', '')
  return `---\ntitle: ${JSON.stringify(title)}\n---\n\n${body}`
}
