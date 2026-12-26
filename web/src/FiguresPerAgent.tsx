// Figures per agent in the administration (ADR 0021): whether they are on, who turned them on or off
// and when, and the button that does, after the notice when it turns them on.
import { useEffect, useId, useRef, useState } from 'react'
import { figuresPerAgentRecord, switchFiguresPerAgent } from './api/client'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { WorkingStateMark } from './StateMark'
import { useToast } from './toastContext'
import { useAction, useLoad } from './useAction'

const loadRecord = () => figuresPerAgentRecord()

/** For who manages roles and has access to all customers, as the Roles tab is. */
export function FiguresPerAgentCard({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, formatTime } = useI18n()
  const record = useLoad(loadRecord, onSignedOut)
  const action = useAction(onSignedOut)
  const toast = useToast()
  const [reading, setReading] = useState(false)
  const notice = useRef<HTMLDivElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  // What was pressed goes, with the notice or with the button that opens it: the keyboard follows,
  // to the notice as it opens and to the card's button as it closes.
  const moveFocus = useRef(false)
  const noticeId = useId()
  // The last time in the record says how they are now.
  const last = record.data?.[0]
  const on = last?.on ?? false

  useEffect(() => {
    if (!moveFocus.current) return
    moveFocus.current = false
    ;(reading ? notice : button).current?.focus()
  }, [reading])

  function show(open: boolean) {
    moveFocus.current = true
    action.clear()
    setReading(open)
  }

  function change(to: boolean) {
    // Not by disabling the button, which would lose the keyboard's place when the core refuses.
    if (action.busy) return
    if (!to && !window.confirm(t('figuresPerAgent.confirmOff'))) return
    void action.run(() => switchFiguresPerAgent(to)).then(async (ok) => {
      if (!ok) return
      await record.reload()
      toast({ message: t(to ? 'figuresPerAgent.turnedOn' : 'figuresPerAgent.turnedOff') })
      if (to) show(false)
    })
  }

  return (
    <Card title={t('figuresPerAgent.title')} line={t('figuresPerAgent.who')}>
      <Problem error={record.error} />
      {!record.data
        ? <p className="muted loading-line" role="status">{record.error === null ? t('figuresPerAgent.loading') : ''}</p>
        : (
          <>
            <p className="figures-state">
              <WorkingStateMark state={on ? 'on' : 'off'}>{t(on ? 'figuresPerAgent.on' : 'figuresPerAgent.off')}</WorkingStateMark>
              {last && (
                <span className="hint">
                  {t(on ? 'figuresPerAgent.onBy' : 'figuresPerAgent.offBy', { name: last.agent_name, date: formatTime(last.at) })}
                </span>
              )}
            </p>
            <p>{t(on ? 'figuresPerAgent.whileOn' : 'figuresPerAgent.whileOff')}</p>
            {reading && !on ? (
              <div ref={notice} className="warning figures-notice" role="group" aria-labelledby={noticeId} tabIndex={-1}>
                <h3 id={noticeId}>{t('figuresPerAgent.notice')}</h3>
                <p>{t('figuresPerAgent.noticeFollowed')}</p>
                <p>{t('figuresPerAgent.noticeLaws')}</p>
                <p>{t('figuresPerAgent.noticeObligations')}</p>
                <Problem error={action.error} />
                <div className="role-actions">
                  <button type="button" className="primary" onClick={() => change(true)}>{t('figuresPerAgent.confirm')}</button>
                  <button type="button" className="quiet" onClick={() => { if (!action.busy) show(false) }}>{t('action.cancel')}</button>
                </div>
              </div>
            ) : (
              <>
                <Problem error={action.error} />
                <div>
                  {on
                    ? <button ref={button} type="button" onClick={() => change(false)}>{t('figuresPerAgent.turnOff')}</button>
                    : <button ref={button} type="button" onClick={() => show(true)}>{t('figuresPerAgent.turnOn')}</button>}
                </div>
              </>
            )}
            {record.data.length > 1 && (
              <details>
                <summary>{t('figuresPerAgent.record')}</summary>
                <ul className="figures-record">
                  {record.data.map((s, i, all) => (
                    <li key={all.length - i}>
                      {t(s.on ? 'figuresPerAgent.onBy' : 'figuresPerAgent.offBy', { name: s.agent_name, date: formatTime(s.at) })}
                    </li>
                  ))}
                </ul>
              </details>
            )}
          </>
        )}
    </Card>
  )
}
