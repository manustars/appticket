// What an avatar shows of a name (Avatar.tsx): its initials, in one of five tints.

/** A word's first letter with the accents written after it, or its first digit. */
const firstLetterOrDigit = /\p{L}\p{M}*|\p{N}/u

/**
 * The initials of a name: the first letter of its first word and of its last, in capitals; of a
 * name of one word, such as an address, its first letter alone. Words without a letter or a digit
 * are passed over, and a name without any has no initials.
 */
export function initials(name: string): string {
  const letters = name.split(/\s+/).flatMap((word) => firstLetterOrDigit.exec(word)?.[0] ?? [])
  const chosen = letters.length > 1 ? [letters[0], letters[letters.length - 1]] : letters
  return chosen.join('').normalize('NFC').toUpperCase()
}

/** How many tints an avatar can have (`.avatar.tint-0` to `.tint-4` in index.css). */
export const tintCount = 5

/**
 * The tint of a name, from 0 to 4: the same wherever the name is shown and however it is
 * capitalized, so that somebody is recognized by their colour from one list to the next. It tells
 * people apart at a glance and says nothing: the initials and the name beside them do.
 */
export function tintOf(name: string): number {
  let sum = 0
  for (const letter of name.trim().toLowerCase()) sum += letter.codePointAt(0)!
  return sum % tintCount
}
