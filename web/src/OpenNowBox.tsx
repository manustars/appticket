// The headline figure of the tickets open or waiting at this moment, with how many of them wait for the
// help desk: the same on every tab of the statistics that has it.
import type { StatisticsOpenNow } from './api/client'
import { CountBox } from './CountBox'
import { useI18n } from './i18n/context'

export function OpenNowBox({ openNow }: { openNow: StatisticsOpenNow }) {
  const { t, formatNumber } = useI18n()
  return (
    <CountBox label={t('statistics.team.openNow')} value={formatNumber(openNow.tickets)} empty={openNow.tickets === 0}
      line={t('statistics.team.waitingForHelpDesk', { count: openNow.waiting_for_help_desk })} />
  )
}
