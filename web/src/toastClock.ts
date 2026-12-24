// How long a toast stays (Toast.tsx): six seconds, not counting the time it is held, which is while
// the pointer is on it or the keyboard is in it, so that its action does not go from under whoever
// is about to press it.

/** How long a toast stays, in milliseconds. */
export const toastLife = 6000

/** What is left of a toast's time, and since when it has been running out: null while held. */
export interface ToastClock {
  left: number
  since: number | null
}

/**
 * The clock of a toast shown at `now`: held from the start when it is shown where something holds
 * it already, as in place of a toast the pointer is on.
 */
export const shownAt = (now: number, isHeld = false): ToastClock => ({ left: toastLife, since: isHeld ? null : now })

/** What is left at `now`: nothing once its time is over, never less. */
export const leftAt = (clock: ToastClock, now: number): number =>
  clock.since === null ? clock.left : Math.max(0, clock.left - (now - clock.since))

/** The clock held from `now`: it keeps what is left until it is released. */
export const held = (clock: ToastClock, now: number): ToastClock =>
  clock.since === null ? clock : { left: leftAt(clock, now), since: null }

/** The clock released at `now`: it goes on from what was left. */
export const released = (clock: ToastClock, now: number): ToastClock =>
  clock.since === null ? { left: clock.left, since: now } : clock
