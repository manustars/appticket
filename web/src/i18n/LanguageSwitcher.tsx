import { useI18n } from './context'
import { languages, locales, type Locale } from './locale'

/** Switches the UI's language; `onChoose` hears of each choice too, as the portal keeps it. */
export function LanguageSwitcher({ onChoose }: { onChoose?: (locale: Locale) => void } = {}) {
  const { locale, setLocale, t } = useI18n()
  return (
    <select className="language" aria-label={t('language.label')} value={locale}
      onChange={(e) => {
        const chosen = e.target.value as Locale
        setLocale(chosen)
        onChoose?.(chosen)
      }}>
      {locales.map((l) => (
        <option key={l} value={l} lang={l}>{languages[l].name}</option>
      ))}
    </select>
  )
}
