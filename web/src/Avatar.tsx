// An avatar of initials: somebody's initials in a circle, in a tint that follows their name (.avatar
// in index.css). It stands beside the name, which says who it is: the avatar is hidden from screen
// readers.
import { initials, tintOf } from './initials'

export function Avatar({ name, large = false }: { name: string; large?: boolean }) {
  return (
    <span className={`avatar tint-${tintOf(name)}${large ? ' large' : ''}`} aria-hidden="true">{initials(name)}</span>
  )
}
