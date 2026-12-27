// What the statistics say of figures per agent themselves: that they are on, and since when, to every agent,
// or that they are off, and where they are turned on.
import { allowedAdminTabs } from './adminTabs'
import { figuresPerAgent } from './api/client'
import { useI18n } from './i18n/context'
import { useOnPaper } from './paper'
import { adminHref } from './route'
import { useSession } from './session'
import { useLoad } from './useAction'

/** `ofAgent`: whether the figures under it are filtered on an agent, of which it says what they are. */
export function PerAgentOn({ since, ofAgent }: { since: string; ofAgent: boolean }) {
  const { t, formatTime } = useI18n()
  return (
    <p className="notice">
      {t('statistics.agentsOn', { date: formatTime(since) })}
      {ofAgent && <><br />{t('statistics.agentChosen')}</>}
    </p>
  )
}

/** With a link for who can go where they are turned on. */
export function PerAgentOff() {
  const { t } = useI18n()
  const roles = allowedAdminTabs(useSession()).some(({ id }) => id === 'roles')
  const onPaper = useOnPaper()
  return (
    <p className="notice">
      {t('statistics.team.agentsOff')}
      {roles && !onPaper && <>{' '}<a href={adminHref('roles')}>{t('statistics.team.openRoles')}</a></>}
    </p>
  )
}

const loadState = () => figuresPerAgent()

/** Which of the two it is, beside the refusal of a filter on an agent, which comes with no figures to say it. */
export function PerAgentAsItIs({ onSignedOut }: { onSignedOut: () => void }) {
  const { data } = useLoad(loadState, onSignedOut)
  if (!data) return null
  return data.since ? <PerAgentOn since={data.since} ofAgent={false} /> : <PerAgentOff />
}
