// A requester opens a ticket of their own in the portal (docs/domain-rules.md, "Portal"): a title,
// a topic chosen level by level among those the portal offers, optionally an active asset they
// hold, and the message saying what they need. The help desk's replies come by e-mail, to the
// address they signed in with.
import { useEffect, useId, useState, type FormEvent } from 'react'
import { listHeldAssets, listOfferedTopics, openPortalTicket, Refused } from '../api/client'
import { Card } from '../Card'
import { useI18n } from '../i18n/context'
import { go } from '../route'
import { chainTo, type PickableTopic } from '../topicTree'
import { TopicPicker } from '../TopicPicker'
import { useAction, useLoad } from '../useAction'
import { WaitingButton } from '../WaitingButton'
import { BackToList, type OfCustomer } from './PortalTickets'
import { portalHomeHref, portalTicketHref } from './route'

const loadTopics = () => listOfferedTopics()
const loadAssets = () => listHeldAssets()

export function NewPortalTicket({ address, ofCustomer, onSignedOut }: {
  /** The address the requester signed in with, where the replies go. */
  address: string
  /** Their customer's name for a key requester, as the list last said it; undefined until known. */
  ofCustomer: OfCustomer
  onSignedOut: () => void
}) {
  const { t, errorText } = useI18n()
  const id = useId()
  const action = useAction(onSignedOut)
  const assets = useLoad(loadAssets, onSignedOut)
  const [offered, setOffered] = useState<PickableTopic[] | null>(null)
  const [title, setTitle] = useState('')
  const [message, setMessage] = useState('')
  const [chosenTopic, setChosenTopic] = useState<string | null>(null)
  const [chosenAsset, setChosenAsset] = useState('')
  // Counts the refusals, so that the topic's fields read the list again after one: a topic may
  // have been retired or hidden since the list was read.
  const [refusals, setRefusals] = useState(0)
  // The form opens at its top, wherever the list was scrolled to.
  useEffect(() => { window.scrollTo(0, 0) }, [])

  // A choice the lists read again no longer offer is no choice.
  const topicId = chosenTopic && offered && chainTo(offered, chosenTopic) ? chosenTopic : null
  const assetId = assets.data?.some((a) => a.id === chosenAsset) ? chosenAsset : ''
  const ready = title.trim() !== '' && message.trim() !== '' && topicId !== null
  // The browser asks for each field left empty; a title or a message of spaces only, it does not.
  // Said once the requester tries to open the ticket, until the fields are filled.
  const [tried, setTried] = useState(false)
  const incomplete = tried && !ready

  function submit(event: FormEvent) {
    event.preventDefault()
    setTried(true)
    if (!ready) return
    let number = 0
    void action.run(async () => {
      number = await openPortalTicket({
        title: title.trim(),
        message: message.trim(),
        topic_id: topicId,
        asset_id: assetId || null,
      })
    }).then((ok) => {
      if (ok) {
        go(portalTicketHref(number))
        return
      }
      // The refusal is said, rather than the fields its choice leaves empty once the lists are
      // read again.
      setTried(false)
      setRefusals((n) => n + 1)
      void assets.reload()
    })
  }

  // A topic or an asset no longer offered is not found: said in the requester's language.
  const refusal = incomplete ? t('portal.new.incomplete')
    : action.error === null ? null
      : action.error instanceof Refused && action.error.status === 404 ? t('portal.new.gone')
        : errorText(action.error)

  return (
    <>
      <BackToList ofCustomer={ofCustomer} />
      <h1>{t('portal.new.heading')}</h1>
      <Card className="portal-new-ticket" label={t('portal.new.heading')}>
        <form className="stacked" onSubmit={submit}>
          <p className="hint">{t('portal.new.intro', { address })}</p>
          <label>
            {t('portal.new.title')}
            <input required value={title} readOnly={action.busy} autoFocus onChange={(e) => setTitle(e.target.value)} />
          </label>
          <div className="topic-field">
            <label htmlFor={`${id}-topic`}>{t('portal.new.topic')}</label>
            <TopicPicker key={refusals} id={`${id}-topic`} topic={topicId ? { id: topicId } : null}
              busy={action.busy} load={loadTopics} required onTopics={setOffered}
              onChoose={(chosen) => {
                setChosenTopic(chosen)
                return Promise.resolve(true)
              }} onSignedOut={onSignedOut} />
          </div>
          {offered?.length === 0 && <p className="warning" role="status">{t('portal.new.noTopics')}</p>}
          {assets.data !== null && assets.data.length > 0 && (
            <label>
              {t('portal.new.asset')}
              <select value={assetId} disabled={action.busy} onChange={(e) => setChosenAsset(e.target.value)}>
                <option value="">{t('portal.new.noAsset')}</option>
                {assets.data.map((asset) => (
                  <option key={asset.id} value={asset.id}>
                    {t('portal.new.assetOption', { name: asset.name, kind: asset.kind })}
                  </option>
                ))}
              </select>
            </label>
          )}
          <label>
            {t('portal.new.message')}
            <textarea required rows={8} value={message} readOnly={action.busy} placeholder={t('portal.new.messagePlaceholder')}
              onChange={(e) => setMessage(e.target.value)} />
          </label>
          {refusal !== null && <p className="error" role="alert">{refusal}</p>}
          <div className="portal-new-ticket-foot">
            <button type="button" onClick={() => go(portalHomeHref)}>{t('action.cancel')}</button>
            <WaitingButton type="submit" busy={action.busy}>{t('portal.new.submit')}</WaitingButton>
          </div>
        </form>
      </Card>
    </>
  )
}
