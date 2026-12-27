// Files the browser saves.

/** Offers `content` as a file named `name` to save. */
export function download(name: string, content: Blob) {
  const url = URL.createObjectURL(content)
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  // The browser reads the file after the click has been handled, not during it.
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

/** The name the core gives a file in `content-disposition`; `otherwise` when something in between took it off. */
export function nameOfFile(disposition: string | null, otherwise: string): string {
  return /filename="([\w.-]+)"/.exec(disposition ?? '')?.[1] ?? otherwise
}
