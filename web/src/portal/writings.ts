// What the requester writes on their tickets and has not sent, by ticket, kept while they go from
// one ticket to another; in memory only, so until the page is reloaded or they sign out. A message
// being sent is kept here too, and not in the form that sent it, which goes when another ticket
// opens: coming back finds it being sent, or refused, and it is neither lost nor sent twice.

export interface Writing {
  body: string
  /** It is being sent, and cannot change. */
  sending: boolean
  /** Why it could not be sent the last time; null when it was not refused. */
  error: unknown
}

const nothing: Writing = { body: '', sending: false, error: null }

export interface Writings {
  /** What is written on a ticket: the same object until it changes. */
  on: (number: number) => Writing
  /** The requester changed the text; not while it is being sent. */
  write: (number: number, body: string) => void
  /**
   * Sends what is written on a ticket with `deliver`, whose answer it gives. Sent, the ticket has
   * nothing written on it; refused, it keeps the text and the reason, which is thrown too.
   */
  send: <T>(number: number, deliver: (body: string) => Promise<T>) => Promise<T>
  /** Calls `told` on every change, until the function it gives is called. */
  subscribe: (told: () => void) => () => void
}

export function createWritings(): Writings {
  const kept = new Map<number, Writing>()
  const listeners = new Set<() => void>()

  const on = (number: number) => kept.get(number) ?? nothing
  const keep = (number: number, writing: Writing) => {
    if (writing === nothing) kept.delete(number)
    else kept.set(number, writing)
    for (const told of listeners) told()
  }

  return {
    on,
    write(number, body) {
      if (!on(number).sending) keep(number, { ...on(number), body })
    },
    async send(number, deliver) {
      const { body } = on(number)
      keep(number, { body, sending: true, error: null })
      try {
        const answer = await deliver(body)
        keep(number, nothing)
        return answer
      } catch (error) {
        keep(number, { body, sending: false, error })
        throw error
      }
    },
    subscribe(told) {
      listeners.add(told)
      return () => { listeners.delete(told) }
    },
  }
}
