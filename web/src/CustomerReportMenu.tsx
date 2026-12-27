// The report for the customer that the statistics are filtered on, in the page's head: a button that opens
// its two forms, the PDF and the CSV file, or why there is none.
import { useI18n } from './i18n/context'
import { useMenu } from './useMenu'
import { WaitingButton } from './WaitingButton'

/** `ofAgent`: whether the page is filtered on an agent too, whose figures are not for a customer. */
export function CustomerReportMenu({ busy, disabled, ofAgent, onPdf, onCsv }: {
  busy: boolean
  disabled: boolean
  ofAgent: boolean
  onPdf: () => void
  onCsv: () => void
}) {
  const { t } = useI18n()
  const { open, wrapper, button, id, toggle, close, onBlur } = useMenu()
  const choice = (make: () => void) => () => { close(); make() }
  return (
    <div className="view-menu report-menu" ref={wrapper} onBlur={onBlur}>
      <WaitingButton ref={button} busy={busy} disabled={disabled} aria-expanded={open} aria-controls={open ? id : undefined} onClick={toggle}>
        {t('statistics.report')} <span aria-hidden="true">▾</span>
      </WaitingButton>
      {open && (
        <div id={id} className="view-menu-list">
          <p className="hint">{t(ofAgent ? 'statistics.report.notOfAgent' : 'statistics.report.hint')}</p>
          {!ofAgent && (
            <>
              <button type="button" onClick={choice(onPdf)}>{t('statistics.report.pdf')}</button>
              <button type="button" onClick={choice(onCsv)}>{t('statistics.report.csv')}</button>
            </>
          )}
        </div>
      )}
    </div>
  )
}
