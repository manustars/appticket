// On paper a page has no controls to press, so its pieces show at once what those would, or say what is left
// out: the statistics (StatisticsPaper.tsx) are drawn there by the same pieces as on the screen, which ask here
// where they are.
import { createContext, useContext } from 'react'

export const OnPaper = createContext(false)

/** Whether what is drawn is for paper. */
export const useOnPaper = () => useContext(OnPaper)

/**
 * How wide a chart is drawn for paper, in pixels, so that its words keep their size: about what a card
 * leaves it on an A4 or a Letter page, upright, which it then fills (.statistics-paper in index.css).
 * There is nothing to measure, as the paper is not laid out until the browser prints.
 */
export const paperChartWidth = 672
