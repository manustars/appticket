// The views of remote access an asset's add-ons offer (ADR 0014), as an asset's page and the asset
// list show them: in the product's order, each with the add-ons that offer it.
import type { Asset, RemoteAccessOffer, RemoteAccessView } from './api/client'

/** The views in the product's order, which the buttons keep. */
export const views: readonly RemoteAccessView[] = ['desktop', 'terminal', 'files']

/** The add-ons asked about an asset: its source, then those linked to it, as the core orders them. */
export const addonsOf = (a: Pick<Asset, 'source_addon' | 'linked_addons'>): string[] =>
  [...(a.source_addon ? [a.source_addon] : []), ...a.linked_addons.map((l) => l.addon)]

/** An add-on that offers a view, and whether the asset can be reached through it now. */
export interface Offer {
  addon: string
  /** The display name the add-on gave; null for none. */
  displayName: string | null
  online: boolean
}

/** A view of remote access and the add-ons that offer it, in the order they were given. */
export interface ViewOffers {
  view: RemoteAccessView
  offers: Offer[]
}

/**
 * The views offered on the asset, each with the add-ons of `addons` that offer it, as `offered`
 * says for each, with the display name each gave, as `displayName` says: the core reads them
 * again when a view is opened, so only what they offer now is shown. Views no add-on offers are
 * left out.
 */
export function offersByView(
  addons: readonly string[],
  offered: (addon: string) => RemoteAccessOffer | null | undefined,
  displayName: (addon: string) => string | null,
): ViewOffers[] {
  return views.map((view) => ({
    view,
    offers: addons.flatMap((addon) => {
      const offer = offered(addon)
      return offer?.views.includes(view) ? [{ addon, displayName: displayName(addon), online: offer.online }] : []
    }),
  })).filter((v) => v.offers.length > 0)
}
