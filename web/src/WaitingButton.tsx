// A button that waits while a change is under way: it looks disabled and does nothing, but keeps the
// keyboard, which a disabled button would lose.
import type { ComponentProps } from 'react'

/** `busy`: whether to wait. As a submit button it holds back Enter in the form's fields too. */
export function WaitingButton({ busy, className, onClick, type = 'button', ...rest }: ComponentProps<'button'> & {
  busy: boolean
}) {
  return (
    <button {...rest} type={type} className={className ? `waits ${className}` : 'waits'} aria-disabled={busy || undefined}
      onClick={(e) => {
        if (busy) e.preventDefault()
        else onClick?.(e)
      }} />
  )
}
