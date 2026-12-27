import { useI18n } from './i18n/context'
import { chooseTheme, themes, useTheme, type Theme } from './theme'

export function ThemeSwitcher() {
  const { t } = useI18n()
  const theme = useTheme()
  return (
    <select className="theme" aria-label={t('theme.label')} value={theme}
      onChange={(e) => chooseTheme(e.target.value as Theme)}>
      {themes.map((choice) => (
        <option key={choice} value={choice}>{t(`theme.${choice}`)}</option>
      ))}
    </select>
  )
}
