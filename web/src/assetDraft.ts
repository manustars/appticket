// An asset being edited, in the customer's assets and on its own page alike.
import type { Asset } from './api/client'

/** What is picked and typed for the asset being edited. */
export interface Draft {
  id: string
  /** The add-on it comes from: only that add-on changes its kind, name, serial number and site. */
  source: string | null
  kindId: string
  name: string
  serialNumber: string
  siteId: string
  holderId: string
}

export const draftOf = (a: Asset): Draft => ({
  id: a.id,
  source: a.source_addon ?? null,
  kindId: a.kind_id,
  name: a.name,
  serialNumber: a.serial_number ?? '',
  siteId: a.site?.id ?? '',
  holderId: a.holder?.id ?? '',
})
