// Importing customers, sites, requesters and assets from CSV files: a preview first, then the
// import itself, and the rows left out to download, correct and import again.
import { useId, useRef, useState } from 'react'
import { applyImport, previewImport, Refused, type ImportFile, type ImportKind, type ImportReport, type ImportRow } from './api/client'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { PageHead } from './PageHead'
import { Problem } from './Problem'
import { customersHref } from './route'
import { useSession } from './session'
import { Tag, type TagTone } from './Tag'
import { useAction } from './useAction'
import { useKeyboardPlace } from './useKeyboardPlace'
import { WaitingButton } from './WaitingButton'

/** The kinds this screen imports, in the order an import takes them, with their columns. */
const kinds: { kind: ImportKind; columns: string[] }[] = [
  {
    kind: 'customers',
    columns: ['name', 'external_system', 'external_name', 'legal_name', 'tax_id', 'tax_country',
      'address', 'phone', 'website', 'notes'],
  },
  { kind: 'sites', columns: ['customer', 'customer_external_system', 'customer_external_name', 'name', 'address'] },
  {
    kind: 'requesters',
    columns: ['customer', 'customer_external_system', 'customer_external_name', 'email_addresses', 'name',
      'phone_numbers', 'job_title', 'site', 'notes'],
  },
  {
    kind: 'assets',
    columns: ['customer', 'customer_external_system', 'customer_external_name', 'name', 'serial_number', 'kind',
      'site', 'holder'],
  },
]

/** How each outcome's tag stands out. An update and a row left as it is are quiet: their words tell them apart, and the latter's row is dimmed. */
const outcomeTones: Partial<Record<ImportRow['outcome'], TagTone>> = { create: 'accent', left_out: 'danger' }

/** A file the browser could not read as UTF-8. */
class NotUtf8 extends Error {}

/** The file's text, its byte order mark kept so that the rows left out come back with it. */
async function readText(file: File): Promise<string> {
  try {
    return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(await file.arrayBuffer())
  } catch {
    throw new NotUtf8(file.name)
  }
}

/** Offers `text` as a file named `name` to save. */
function download(name: string, text: string) {
  const url = URL.createObjectURL(new Blob([text], { type: 'text/csv;charset=utf-8' }))
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  // The browser reads the file after the click has been handled, not during it.
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

export function Import({ onSignedOut }: { onSignedOut: () => void }) {
  const { t } = useI18n()
  const id = useId()
  const { can, allCustomers } = useSession()
  // Assets only for an agent who manages the catalog too.
  const importsAssets = can('catalog.manage')
  const offered = kinds.filter(({ kind }) => kind !== 'assets' || importsAssets)
  const previewing = useAction(onSignedOut)
  const applying = useAction(onSignedOut)
  const busy = previewing.busy || applying.busy
  const [chosen, setChosen] = useState<Partial<Record<ImportKind, File>>>({})
  // The files as previewed: applying sends exactly these, so that what was seen is what is imported.
  const [previewed, setPreviewed] = useState<ImportFile[] | null>(null)
  const [report, setReport] = useState<ImportReport | null>(null)
  const [unreadable, setUnreadable] = useState<string | null>(null)
  const applyButton = useRef<HTMLButtonElement>(null)
  const placeKeyboard = useKeyboardPlace()

  function choose(kind: ImportKind, file: File | undefined) {
    setChosen((c) => ({ ...c, [kind]: file }))
    forget()
  }

  /** What the last preview or import said, of files no longer the ones chosen or about to be read again. */
  function forget() {
    setPreviewed(null)
    setReport(null)
    setUnreadable(null)
    previewing.clear()
    applying.clear()
  }

  function preview() {
    forget()
    void previewing.run(async () => {
      const files: ImportFile[] = []
      for (const { kind } of offered) {
        const file = chosen[kind]
        if (!file) continue
        try {
          files.push({ kind, content: await readText(file) })
        } catch (e) {
          if (e instanceof NotUtf8) {
            setUnreadable(e.message)
            return
          }
          throw e
        }
      }
      setReport(await previewImport(files))
      setPreviewed(files)
    })
  }

  function apply() {
    if (!previewed) return
    const from = applyButton.current
    void applying.run(async () => {
      setReport(await applyImport(previewed))
      setPreviewed(null)
    }).then((done) => {
      // The button has gone with the import: the keyboard goes on from what it did.
      if (done && from) placeKeyboard(from, `${id}-status`)
    })
  }

  const nothingChosen = !offered.some(({ kind }) => chosen[kind])
  // Importing belongs to the whole installation: reached by its address, the page says so instead
  // of offering files the core would refuse.
  if (!allCustomers) {
    return (
      <div className="page">
        <PageHead back={{ href: customersHref, label: t('customer.back') }} title={t('import.title')} />
        <p className="notice">{t('import.needsAllCustomers')}</p>
      </div>
    )
  }
  return (
    <div className="page import-page">
      <PageHead back={{ href: customersHref, label: t('customer.back') }} title={t('import.title')} />
      <p className="description">{t('import.intro')}</p>
      <Card title={t('import.step.files')}>
        <div className="stacked import-files">
          {offered.map(({ kind, columns }) => (
            <label key={kind}>
              {t(`import.file.${kind}`)}
              {/* Not while the core reads the files: its answer is about those that were chosen. */}
              <input type="file" accept=".csv,text/csv" aria-describedby={`${id}-${kind}`} disabled={busy}
                onChange={(e) => choose(kind, e.target.files?.[0])} />
              <span className="hint" id={`${id}-${kind}`}>
                {t('import.columns', { columns: columns.join(', ') })}
              </span>
            </label>
          ))}
        </div>
        <p className="hint">
          {t(importsAssets ? 'import.filesHint' : 'import.filesHintWithoutAssets')}
        </p>
        <WaitingButton busy={busy} disabled={nothingChosen} onClick={preview}>{t('import.preview')}</WaitingButton>
        {unreadable && <p className="error" role="alert">{t('import.notUtf8', { file: unreadable })}</p>}
        <NotImported error={previewing.error} />
      </Card>
      <Card title={t('import.step.preview')}>
        {!report && <p className="hint">{t('import.previewHint')}</p>}
        <p id={`${id}-status`} className="import-status" role="status" tabIndex={-1}>
          {report && t(report.applied ? 'import.applied' : 'import.previewed')}
        </p>
        {!report?.applied && (
          <WaitingButton ref={applyButton} className="primary" busy={busy} disabled={!previewed} onClick={apply}>
            {t('import.apply')}
          </WaitingButton>
        )}
        <NotImported error={applying.error} />
      </Card>
      {report?.files.map((file) => (
        <FileResult key={file.kind} kind={file.kind} rows={file.rows} leftOut={file.left_out ?? null}
          applied={report.applied} />
      ))}
    </div>
  )
}

/** Why the core did not take the files: one over its limit is refused before it reads them, without its own words. */
function NotImported({ error }: { error: unknown }) {
  const { t } = useI18n()
  if (error instanceof Refused && error.status === 413) {
    return <p className="error" role="alert">{t('import.tooLarge')}</p>
  }
  return <Problem error={error} />
}

function FileResult({ kind, rows, leftOut, applied }: {
  kind: ImportKind
  rows: ImportRow[]
  leftOut: string | null
  applied: boolean
}) {
  const { t, formatNumber } = useI18n()
  const count = (outcome: ImportRow['outcome']) => rows.filter((r) => r.outcome === outcome).length
  return (
    <Card title={t(`import.file.${kind}`)} actions={leftOut && (
      <button type="button" onClick={() => download(`${kind}-left-out.csv`, leftOut)}>
        {t('import.downloadLeftOut')}
      </button>
    )}>
      <ul className="import-counts">
        <li>{t(applied ? 'import.count.created' : 'import.count.create', { count: count('create') })}</li>
        <li>{t(applied ? 'import.count.updated' : 'import.count.update', { count: count('update') })}</li>
        <li>{t('import.count.unchanged', { count: count('unchanged') })}</li>
        <li>{t('import.count.leftOut', { count: count('left_out') })}</li>
      </ul>
      {leftOut && <p className="hint">{t('import.leftOutHint')}</p>}
      {rows.length > 0 && (
        <div className="table-scroll">
          <table className="data import-rows">
            <thead>
              <tr>
                <th className="figure">{t('import.line')}</th>
                <th>{t('import.row')}</th>
                <th>{t('import.outcome')}</th>
                <th>{t('import.detail')}</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row) => (
                <tr key={row.line} className={`outcome-${row.outcome}`}>
                  <td className="figure">{formatNumber(row.line)}</td>
                  <td className="wrap">{row.label || <span className="muted">—</span>}</td>
                  <td><Tag tone={outcomeTones[row.outcome]}>{t(`import.outcome.${row.outcome}`)}</Tag></td>
                  <td className="wrap">
                    {row.reason ?? (row.changes.length > 0 && t('import.changes', { columns: row.changes.join(', ') }))}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Card>
  )
}
