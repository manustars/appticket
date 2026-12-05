import { useState } from 'react'
import { useI18n } from './i18n/context'
import { chooseTheme, currentTheme, themes, type Theme } from './theme'

export function ThemeSwitcher() {
  const { t } = useI18n()
  const [theme, setTheme] = useState(currentTheme)
  return (
    <select className="theme" aria-label={t('theme.label')} value={theme}
      onChange={(e) => {
        const chosen = e.target.value as Theme
        chooseTheme(chosen)
        setTheme(chosen)
      }}>
      {themes.map((choice) => (
        <option key={choice} value={choice}>{t(`theme.${choice}`)}</option>
      ))}
    </select>
  )
}
