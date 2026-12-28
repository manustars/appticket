// A refusal the core names with a code reads in the agent's language; any other as the core sent it.
import { describe, expect, it } from 'vitest'
import openapi from '../../openapi.json'
import { BrokenOff, Refused } from '../api/client'
import en from './locales/en.json'
import it_ from './locales/it.json'
import type { Loaded } from './locale'
import { createI18n } from './translate'

const words = {
  en: createI18n({ locale: 'en', catalog: en } as Loaded, () => {}),
  it: createI18n({ locale: 'it', catalog: it_ } as Loaded, () => {}),
}
const said = (code: Refused['code']) => {
  const refused = new Refused(409, 'What the core says.', code)
  return [words.en.errorText(refused), words.it.errorText(refused)]
}

describe('what a refusal says', () => {
  it.each([
    ['retiring_default_sla', 'The default SLA cannot be retired: make another SLA the default first.',
      'Lo SLA predefinito non può essere dismesso: prima rendi predefinito un altro SLA.'],
    ['sla_already_retired', 'The SLA is already retired.', 'Lo SLA è già dismesso.'],
    ['retired_sla_as_default', 'A retired SLA cannot be the default.', 'Uno SLA dismesso non può essere quello predefinito.'],
    ['unknown_time_zone',
      'The product does not know this time zone: write its name in the IANA time-zone database, letter for letter, such as Europe/Rome.',
      'Il prodotto non conosce questo fuso orario: scrivi il suo nome nel database IANA dei fusi orari, lettera per lettera, per esempio Europe/Rome.'],
    ['share_to_respect_out_of_range', 'The share of deadlines to respect goes from 1 to 100 percent.',
      'La quota di scadenze da rispettare va da 1 a 100 per cento.'],
    ['at_risk_out_of_range', 'The threshold for at risk goes from 0 to 100 percent.', 'La soglia di rischio va da 0 a 100 per cento.'],
    ['sla_name_taken', 'Another SLA has this name: choose a different one.', 'Un altro SLA ha questo nome: scegline uno diverso.'],
    ['retired_sla_changed', 'The SLA is retired: it can no longer be changed.', 'Lo SLA è dismesso: non si può più modificare.'],
    ['sla_time_without_coverage',
      'This time never passes, as no day has hours: choose the days, count the priority at all hours, or leave the time empty.',
      'Questo tempo non passa mai, perché nessun giorno ha un orario: scegli i giorni, conta la priorità a tutte le ore o lascia vuoto il tempo.'],
    ['sla_time_too_far', 'This time ends too far ahead to be counted: write a smaller one.',
      'Questo tempo finisce troppo lontano per essere contato: scrivine uno più breve.'],
    ['agreed_date_past', 'The date of the intervention is past: choose today or a later day.',
      "La data dell'intervento è passata: scegli oggi o un giorno successivo."],
    ['ticket_not_waiting', 'The ticket is no longer waiting, so its waiting reason was not changed.',
      "Il ticket non è più in attesa: il motivo dell'attesa non è stato cambiato."],
    ['too_many_what_ifs', 'How other SLAs would have gone is being counted: try again in a moment.', "Si sta calcolando come sarebbero andati altri SLA: riprova tra poco."],
    ['what_if_too_long', 'How the SLA would have gone took too long to count: try again later, or save without it.', "Calcolare come sarebbe andato lo SLA richiede troppo tempo: riprova più tardi, o salva senza."],
    ['too_many_exports', 'Other exports are being made: try again in a minute.', 'Sono in corso altre esportazioni: riprova tra un minuto.'],
  ] as const)('%s in each language', (code, english, italian) => {
    expect(said(code)).toEqual([english, italian])
  })

  // Those no form of the UI can be refused with, or whose screen has words of its own.
  const asSent: Refused['code'][] = [
    'waiting_reason_missing', 'agreed_date_missing', 'local_sign_in_off', 'sign_in_links_unavailable', 'sign_in_links_off',
  ]
  const codes = openapi.components.schemas.ProblemCode.enum as NonNullable<Refused['code']>[]
  it.each(codes.filter((code) => !asSent.includes(code)))('%s has a sentence of its own in each language', (code) => {
    const [english, italian] = said(code)
    expect(new Set([english, italian, 'What the core says.']).size).toBe(3)
  })

  it('an answer that did not come whole: not that the core is not reachable', () => {
    const broken = new BrokenOff()
    expect([words.en.errorText(broken), words.it.errorText(broken)]).toEqual([
      'The download was broken off before its end: try again.', 'Il download si è interrotto prima della fine: riprova.'])
  })

  it.each([null, 'waiting_reason_missing'] as const)('%s: what the core sent', (code) => {
    expect(said(code)).toEqual(['What the core says.', 'What the core says.'])
  })
})
