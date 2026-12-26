// The Team tab of the statistics: how the help desk works as a whole. The tickets open now, the
// add-ons' proposals accepted, by kind, and the remote sessions opened, by view. No agent is named.
import type { StatisticsProposals, StatisticsQuery, StatisticsTeam } from './api/client'
import { BarChart } from './BarChart'
import { Card } from './Card'
import type { Series } from './chart'
import { ChartCard } from './ChartCard'
import { CountBox } from './CountBox'
import { Change, FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { MeasureBar } from './MeasureBar'
import { feminineChangeWords, metWords, percentWords, shareChangeWords } from './statisticsWords'

/** Proposals as a share says it: those accepted are the ones met of those decided. */
const asShare = ({ accepted, of, percent }: StatisticsProposals) => ({ met: accepted, of, percent })

export function StatisticsTeamTab({ answer, query }: { answer: StatisticsTeam; query: StatisticsQuery }) {
  const { t, formatNumber } = useI18n()
  const { open_now: openNow } = answer
  // What is of no ticket has none of these, so it is not counted while one is chosen.
  const byTicket = Boolean(query.topic || query.priority || query.origin)
  return (
    <>
      <div className="count-boxes">
        <CountBox label={t('statistics.team.openNow')} value={formatNumber(openNow.tickets)} empty={openNow.tickets === 0}
          line={t('statistics.team.waitingForHelpDesk', { count: openNow.waiting_for_help_desk })} />
        <CountBox label={t('statistics.team.unassigned')} value={formatNumber(openNow.unassigned)}
          empty={openNow.unassigned === 0} tone="warn" line={t('statistics.team.unassignedLine')} />
        <ProposalsBox figure={answer.proposals} />
        <FigureBox label={t('statistics.team.remoteSessions')} figure={answer.remote_sessions} change={feminineChangeWords} />
      </div>
      <p className="muted">{t('statistics.team.nowLine')}</p>
      <div className="share-cards">
        <Proposals answer={answer} query={query} byTicket={byTicket} />
        <RemoteSessions answer={answer} byTicket={byTicket} />
      </div>
    </>
  )
}

/** The share of the proposals accepted: how many of how many, and its change. */
function ProposalsBox({ figure }: { figure: StatisticsTeam['proposals'] }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const share = asShare(figure)
  const change = shareChangeWords({ ...share, before: asShare(figure.before) }, i18n, 'statistics.team.noneDecidedBefore')
  return (
    <CountBox label={t('statistics.team.proposalsAccepted')} value={percentWords(share, i18n)} empty={figure.of === 0} line={(
      <>
        {figure.of === 0 ? t('statistics.team.noneDecidedInPeriod')
          : t('statistics.team.ofDecided', { accepted: formatNumber(figure.accepted), of: formatNumber(figure.of) })}
        <br />
        <Change {...change} />
      </>
    )} />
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
  const title = t('statistics.team.byView')
  const views = answer.remote_sessions_by_view
  const slots = views.map(({ view }) => ({ label: t(`remoteAccess.${view}`), name: t(`remoteAccess.${view}`) }))
  const series: Series<number> = {
    name: t('statistics.team.remoteSessions'), colour: 1, values: views.map(({ opened }) => opened),
  }
  return (
    <ChartCard title={title} line={t(byTicket ? 'statistics.team.byViewOfTickets' : 'statistics.team.byViewLine')}
      none={answer.remote_sessions.value > 0 ? undefined
        : t(byTicket ? 'statistics.team.noRemoteSessionsOfTickets' : 'statistics.team.noRemoteSessions')}
      slotHeading={t('statistics.team.view')} slots={slots} series={[series]}
      chart={<BarChart name={title} slots={slots} series={series} />} />
  )
}
