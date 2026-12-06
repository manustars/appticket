// The icon of an asset kind: a line drawing from a fixed set, chosen for each kind by those who
// manage the catalog, so that agents tell a server from a laptop at a glance.
import type { ReactNode } from 'react'
import type { AssetKindIcon } from './api/client'

/**
 * Each icon's drawing on a 24 × 24 grid, in lines only: the stroke is the text's colour, so that
 * the icon follows the theme and forced colours as the words beside it do. An icon the core adds
 * fails type-checking here until it is drawn.
 */
const drawings: Record<AssetKindIcon, ReactNode> = {
  // A screen on its stand, with the tower beside it.
  workstation: (
    <>
      <rect x="2" y="4" width="13" height="10" rx="1" />
      <path d="M8.5 14v4M5.5 18h6" />
      <rect x="17.5" y="5" width="4.5" height="13" rx="1" />
      <path d="M19.75 8h.01" />
    </>
  ),
  // An open lid over a base wider than it.
  laptop: (
    <>
      <rect x="5" y="5" width="14" height="10" rx="1" />
      <path d="M3.5 15h17l1.5 3.5H2z" />
    </>
  ),
  // Two units in a rack, each with its light and a slot.
  server: (
    <>
      <rect x="3.5" y="4" width="17" height="7" rx="1.5" />
      <rect x="3.5" y="13" width="17" height="7" rx="1.5" />
      <path d="M7 7.5h.01M7 16.5h.01M11 7.5h6M11 16.5h6" />
    </>
  ),
  // A wall of bricks.
  firewall: (
    <>
      <rect x="3" y="4.5" width="18" height="15" rx="1" />
      <path d="M3 9.5h18M3 14.5h18M9 4.5v5M15 4.5v5M6 9.5v5M12 9.5v5M18 9.5v5M9 14.5v5M15 14.5v5" />
    </>
  ),
  // A flat, wide box with a row of ports, a light above each.
  switch: (
    <>
      <rect x="1.5" y="6.5" width="21" height="11" rx="1.5" />
      <rect x="4.5" y="12" width="3" height="3" />
      <rect x="10.5" y="12" width="3" height="3" />
      <rect x="16.5" y="12" width="3" height="3" />
      <path d="M6 9.5h.01M12 9.5h.01M18 9.5h.01" />
    </>
  ),
  // A small rounded box with its lights, and three arcs of signal above it.
  access_point: (
    <>
      <rect x="4.5" y="15.5" width="15" height="5" rx="2.5" />
      <path d="M8 18h.01M11 18h.01" />
      <path d="M10.23 11.23a2.5 2.5 0 0 1 3.54 0M8.11 9.11a5.5 5.5 0 0 1 7.78 0M5.99 6.99a8.5 8.5 0 0 1 12.02 0" />
    </>
  ),
  // A small box with two drive bays side by side and a light under each.
  nas: (
    <>
      <rect x="4" y="3" width="16" height="18" rx="2.5" />
      <rect x="7" y="6" width="4" height="9" rx="1" />
      <rect x="13" y="6" width="4" height="9" rx="1" />
      <path d="M9 18h.01M15 18h.01" />
    </>
  ),
  // Paper going in at the top and coming out at the front.
  printer: (
    <>
      <path d="M7 8V3h10v5" />
      <rect x="3" y="8" width="18" height="8" rx="1.5" />
      <path d="M7 13h10v8H7zM17.5 11h.01" />
    </>
  ),
  // A handset's screen, with the bar at its foot.
  phone: (
    <>
      <rect x="6.5" y="2.5" width="11" height="19" rx="2" />
      <path d="M10.5 18.5h3" />
    </>
  ),
  // A window with its title bar and lines of content.
  application: (
    <>
      <rect x="3" y="4" width="18" height="16" rx="1.5" />
      <path d="M3 8.5h18M5.75 6.25h.01M8.25 6.25h.01M7 12.5h6M7 16h10" />
    </>
  ),
  // A certificate with its seal and ribbon.
  licence: (
    <>
      <path d="M12.5 19H5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v6" />
      <path d="M7.5 7h7M7.5 10.5h5" />
      <circle cx="17" cy="15" r="3" />
      <path d="M15.25 17.5 14.5 22l2.5-1.25L19.5 22l-.75-4.5" />
    </>
  ),
  // A box, for any other kind.
  generic: (
    <>
      <path d="M12 2.75 20.25 7.25v9.5L12 21.25l-8.25-4.5v-9.5z" />
      <path d="M3.75 7.25 12 11.75l8.25-4.5M12 11.75v9.5" />
    </>
  ),
}

/**
 * The icon of an asset kind, named by the kind's name: screen readers read the name, and the
 * pointer shows it, so that the icon says the kind wherever the kind's name is not beside it.
 */
export function KindIcon({ icon, name }: { icon: AssetKindIcon; name: string }) {
  return (
    <svg className="kind-icon" viewBox="0 0 24 24" role="img" aria-label={name} fill="none"
      stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
      <title>{name}</title>
      {drawings[icon]}
    </svg>
  )
}
