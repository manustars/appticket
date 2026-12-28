// Changes of place that are seen to happen, through the browser's view transitions, where it has
// them (::view-transition in index.css): another page or tab, or another ticket, whose old view
// fades away over the new one, and a row that goes to another group of the queue (useMovingRows.ts).
import { flushSync } from 'react-dom'

/**
 * Whether a change is shown as one: not where the browser cannot, nor to whoever asked for less
 * motion, nor over an open dialog, which the browser would draw the change upon.
 */
export const seenToChange = () => 'startViewTransition' in document && !document.hidden
  && !window.matchMedia('(prefers-reduced-motion: reduce)').matches && document.querySelector('dialog[open]') === null

/** What stays in front of the old view while it fades: the bar at the top and the toast. */
const inFront = '.bar, .toast.shown'

/**
 * The window without the boxes given, as a path for clip-path's evenodd: a box is a hole in it.
 * They must not overlap each other.
 */
export function around(width: number, height: number, boxes: readonly Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>[]): string {
  const box = (left: number, top: number, w: number, h: number) => `M${left} ${top}h${w}v${h}h${-w}z`
  return `path(evenodd, "${[box(0, 0, width, height), ...boxes.map((b) => box(b.left, b.top, b.width, b.height))].join('')}")`
}

let fading: ViewTransition | null = null

/**
 * Runs `update`, which draws the new place, and lets the old one fade away over it. Only the old one
 * is given to the browser, as a picture: the new one is the page itself from the first moment, to
 * read, type in and press. The browser takes the picture in its next frame, and `update` runs then,
 * or before what the agent presses in the meantime, so that no key and no press meets the place
 * before. While a view still fades the next one is drawn at once, as when J is held down.
 */
export function changePlace(update: () => void): void {
  const main = document.querySelector('main')
  if (fading) fading.skipTransition()
  if (fading || !main || !seenToChange()) {
    update()
    return
  }
  document.documentElement.style.setProperty('--around', around(window.innerWidth, window.innerHeight,
    [...document.querySelectorAll(inFront)].map((element) => element.getBoundingClientRect())))
  main.style.viewTransitionName = 'place'
  const presses = ['keydown', 'pointerdown'] as const
  let drawn = false
  const draw = () => {
    if (drawn) return
    drawn = true
    presses.forEach((press) => window.removeEventListener(press, draw, true))
    main.style.viewTransitionName = ''
    flushSync(update)
  }
  presses.forEach((press) => window.addEventListener(press, draw, true))
  const transition = document.startViewTransition(draw)
  fading = transition
  // Refused when the window is hidden meanwhile, or another begins: the new place is drawn anyway.
  transition.ready.catch(() => {})
  const over = () => {
    if (fading === transition) fading = null
    document.documentElement.style.removeProperty('--around')
  }
  transition.finished.then(over, over)
}
