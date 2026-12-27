// The Team tab of the statistics: how the help desk works as a whole. The tickets open now, the
// add-ons' proposals accepted, by kind, and the remote sessions opened, by view; and the tickets of each
// agent, only while figures per agent are on and of those the core answers.
import { useId } from 'react'
import type { StatisticsLoad, StatisticsProposals, StatisticsQuery, StatisticsTeam } from './api/client'
import { allowedAdminTabs } from './adminTabs'
import { BarCard } from './BarCard'
import { Card } from './Card'
import { CountBox } from './CountBox'
import { FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { MeasureBar } from './MeasureBar'
import { OpenNowBox } from './OpenNowBox'
import { PartBox } from './PartBox'
import { adminHref, go } from './route'
import { useSession } from './session'
import type { FilteredOn } from './statisticsTabs'
import { feminineChangeWords, metWords, percentWords } from './statisticsWords'
import { Tag } from './Tag'
import { useFirstRows } from './useFirstRows'

/** Proposals as a share says it: those accepted are the ones met of those decided. */
const asShare = ({ accepted, of, percent }: StatisticsProposals) => ({ met: accepted, of, percent })

export function StatisticsTeamTab({ answer, query, filteredOn }: {
  answer: StatisticsTeam
  query: StatisticsQuery
  filteredOn: FilteredOn
}) {
  const { t, formatNumber } = useI18n()
  const { open_now: openNow } = answer
  // What is of no ticket has none of these, so it is not counted while one is chosen.
  const byTicket = Boolean(query.topic || query.priority || query.origin || query.agent)
  return (
    <>
      <div className="count-boxes">
        <OpenNowBox openNow={openNow} />
        {/* None of an agent's tickets is. */}
        {!query.agent && (
          <CountBox label={t('statistics.team.unassigned')} value={formatNumber(openNow.unassigned)}
            empty={openNow.unassigned === 0} tone="warn" line={t('statistics.team.unassignedLine')} />
        )}
        <ProposalsBox figure={answer.proposals} />
        <FigureBox label={t('statistics.team.remoteSessions')} figure={answer.remote_sessions} change={feminineChangeWords} />
      </div>
      <p className="muted">{t(query.agent ? 'statistics.team.nowLineOfAgent' : 'statistics.team.nowLine')}</p>
      {answer.by_agent ? <ByAgent byAgent={answer.by_agent} filtered={query.agent} filteredOn={filteredOn} /> : <PerAgentOff />}
      <div className="share-cards">
        <Proposals answer={answer} query={query} byTicket={byTicket} />
        <RemoteSessions answer={answer} byTicket={byTicket} />
      </div>
    </>
  )
}

/** That there are no figures per agent, and where they are turned on: a link for who can go there. */
function PerAgentOff() {
  const { t } = useI18n()
  const roles = allowedAdminTabs(useSession()).some(({ id }) => id === 'roles')
  return (
    <p className="notice">
      {t('statistics.team.agentsOff')}
      {roles && <>{' '}<a href={adminHref('roles')}>{t('statistics.team.openRoles')}</a></>}
    </p>
  )
}

/**
 * How many tickets each agent has, in the order of their names: numbers alone, with nothing drawn to
 * compare one agent with another. Each row, by the link of its name, leads to the page filtered on that
 * agent, or back to every one from the agent it is `filtered` on.
 */
function ByAgent({ byAgent: { agents, unassigned }, filtered, filteredOn }: {
  byAgent: NonNullable<StatisticsTeam['by_agent']>
  filtered: string | undefined
  filteredOn: FilteredOn
}) {
  const { t, formatNumber } = useI18n()
  const { can } = useSession()
  const choice = useId()
  const { shown, more } = useFirstRows(agents, 'statistics.team.allAgents')
  const title = t('statistics.team.byAgent')
  if (agents.length === 0) return <Card title={title}><p className="empty">{t('statistics.team.noAgent')}</p></Card>
  const href = (id: string) => filteredOn({ agent: id === filtered ? '' : id })
  const figures = (load: StatisticsLoad) => (
    <>
      <td className="figure"><strong>{formatNumber(load.open_now)}</strong></td>
      <td className="figure">{formatNumber(load.waiting_for_help_desk)}</td>
      <td className="figure">{formatNumber(load.waiting)}</td>
      <td className="figure"><strong>{formatNumber(load.resolved)}</strong></td>
    </>
  )
  return (
    <Card title={title}
      line={(
        <>
          {t('statistics.team.byAgentLine')}
          {!can('agents.view_figures') && <>{' '}{t('statistics.team.onlyOwn')}</>}
          <br /><span id={choice}>{t(filtered ? 'statistics.team.agentRowChosen' : 'statistics.team.chooseAgentRow')}</span>
        </>
      )}>
      <div className="table-scroll">
        <table className="share-table opening">
          <thead>
            <tr>
              <th scope="col">{t('statistics.agent')}</th>
              <th scope="col" className="figure">{t('statistics.openNow')}</th>
              <th scope="col" className="figure">{t('statistics.team.waitingForHelpDesk')}</th>
              <th scope="col" className="figure">{t('statistics.team.waiting')}</th>
              <th scope="col" className="figure">{t('statistics.team.resolved')}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map(({ id, name, deactivated, ...load }) => (
              // The name is the link; the rest of the row is a larger target for the mouse.
              <tr key={id} onClick={() => go(href(id))}>
                <th scope="row">
                  <a href={href(id)} aria-current={id === filtered || undefined} aria-describedby={choice}>{name}</a>
                  {deactivated && <> <Tag tone="ended">{t('marker.deactivated')}</Tag></>}
                </th>
                {figures(load)}
              </tr>
            ))}
          </tbody>
          {unassigned && (
            <tfoot>
              <tr>
                <th scope="row">{t('statistics.team.nobody')}</th>
                {figures(unassigned)}
              </tr>
            </tfoot>
          )}
        </table>
      </div>
      {more}
    </Card>
  )
}

/** The share of the proposals accepted: how many of how many, and its change. */
function ProposalsBox({ figure }: { figure: StatisticsTeam['proposals'] }) {
  const { t, formatNumber } = useI18n()
  return (
    <PartBox label={t('statistics.team.proposalsAccepted')} part={asShare(figure)} before={asShare(figure.before)}
      noneBefore="statistics.team.noneDecidedBefore"
      how={figure.of === 0 ? t('statistics.team.noneDecidedInPeriod')
        : t('statistics.team.ofDecided', { accepted: formatNumber(figure.accepted), of: formatNumber(figure.of) })} />
  )
}

/** The proposals decided by kind, with the share accepted of each. */
function Proposals({ answer, query, byTicket }: { answer: StatisticsTeam; query: StatisticsQuery; byTicket: boolean }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const title = t('statistics.team.proposals')
  const line = (
    <>
      {t('statistics.team.proposalsLine')}
      {byTicket && <><br />{t('statistics.team.proposalsOfTickets')}</>}
      {!byTicket && query.customer && <><br />{t('statistics.team.proposalsOfCustomer')}</>}
      {(query.topic || query.priority) && <><br />{t('statistics.team.proposalsAsNow')}</>}
    </>
  )
  if (answer.proposals.of === 0) {
    return <Card title={title} line={line}><p className="empty">{t('statistics.team.noProposals')}</p></Card>
  }
  return (
    <Card title={title} line={line}>
      <div className="table-scroll">
        <table className="share-table">
          <thead>
            <tr>
              <th scope="col">{t('statistics.team.proposal')}</th>
              <th scope="col" className="figure">{t('statistics.team.decided')}</th>
              <th scope="col">{t('statistics.team.accepted')}</th>
            </tr>
          </thead>
          <tbody>
            {answer.proposals_by_kind.map((ofKind) => (
              <tr key={ofKind.kind}>
                <th scope="row">{t(`statistics.team.kind.${ofKind.kind}`)}</th>
                <td className="figure">{formatNumber(ofKind.of)}</td>
                <td>
                  {ofKind.of === 0 ? <span className="muted">{t('statistics.team.noneDecided')}</span> : (
                    <span className="share">
                      <MeasureBar fill={ofKind.accepted / ofKind.of} />
                      <strong>{percentWords(asShare(ofKind), i18n)}</strong>
                      <span className="chart-note">{metWords(asShare(ofKind), i18n)}</span>
                    </span>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Card>
  )
}

/** The remote sessions opened, by what of the asset they opened. */
function RemoteSessions({ answer, byTicket }: { answer: StatisticsTeam; byTicket: boolean }) {
  const { t } = useI18n()
  return (
    <BarCard title={t('statistics.team.byView')}
      line={t(byTicket ? 'statistics.team.byViewOfTickets' : 'statistics.team.byViewLine')}
      none={answer.remote_sessions.value > 0 ? undefined
        : t(byTicket ? 'statistics.team.noRemoteSessionsOfTickets' : 'statistics.team.noRemoteSessions')}
      slotHeading={t('statistics.team.view')} counted={t('statistics.team.remoteSessions')}
      rows={answer.remote_sessions_by_view.map(({ view, opened }) => ({ name: t(`remoteAccess.${view}`), value: opened }))} />
  )
}
