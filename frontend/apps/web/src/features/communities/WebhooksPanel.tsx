import { useEffect, useRef, useState } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'
import type { Channel } from '../../types'

type Webhook = { id: string; channel_id: string; name: string; created_at: string; last_used_at: string | null }
type Created = { webhook: Webhook; token: string; url_path: string }

/** Incoming webhooks of one text channel. The URL holds the secret and is shown only once. */
export function WebhooksPanel({ communityId, channel, onClose, onError }: { communityId: string; channel: Channel; onClose: () => void; onError: (message: string) => void }) {
  const dialogs = useDialogs()
  const base = `/api/v1/communities/${communityId}/channels/${channel.id}/webhooks`
  const [webhooks, setWebhooks] = useState<Webhook[] | null>(null)
  const [fresh, setFresh] = useState<{ name: string; url: string } | null>(null)
  const [copied, setCopied] = useState(false)
  const report = useRef(onError)
  useEffect(() => { report.current = onError })

  useEffect(() => {
    let current = true
    api<{ webhooks: Webhook[] }>(base)
      .then((result) => { if (current) setWebhooks(result.webhooks) })
      .catch((cause) => { if (current) report.current(errorMessage(cause, 'Could not load webhooks')) })
    return () => { current = false }
  }, [base])

  async function create() {
    const name = await dialogs.prompt({ title: `New webhook for #${channel.name}`, label: 'Name shown as the author of its messages', maxLength: 80, confirmLabel: 'Create webhook' })
    if (name === null) return
    try {
      const created = await api<Created>(base, { method: 'POST', body: JSON.stringify({ name }) })
      setWebhooks((list) => [...(list ?? []), created.webhook])
      setFresh({ name: created.webhook.name, url: `${window.location.origin}${created.url_path}` })
      setCopied(false)
    } catch (cause) { onError(errorMessage(cause, 'Could not create webhook')) }
  }

  async function remove(webhook: Webhook) {
    if (!await dialogs.confirm({ title: `Delete webhook ${webhook.name}?`, detail: 'Anything still using its URL will stop working. Messages it already posted stay.', confirmLabel: 'Delete', danger: true })) return
    try {
      await api(`${base}/${webhook.id}`, { method: 'DELETE' })
      setWebhooks((list) => list?.filter((item) => item.id !== webhook.id) ?? null)
      setFresh(null)
    } catch (cause) { onError(errorMessage(cause, 'Could not delete webhook')) }
  }

  async function rotate(webhook: Webhook) {
    if (!await dialogs.confirm({ title: `Rotate webhook ${webhook.name}?`, detail: 'Its current URL will stop working immediately. Update any integrations using it.', confirmLabel: 'Rotate URL', danger: true })) return
    try {
      const created = await api<Created>(`${base}/${webhook.id}/rotate`, { method: 'POST' })
      setFresh({ name: created.webhook.name, url: `${window.location.origin}${created.url_path}` })
      setCopied(false)
    } catch (cause) { onError(errorMessage(cause, 'Could not rotate webhook URL')) }
  }

  async function copy() {
    if (!fresh) return
    try { await navigator.clipboard.writeText(fresh.url); setCopied(true) } catch { onError('Copy is not available here; select the URL and copy it.') }
  }

  return (
    <section className="manager-section webhooks-panel" aria-label={`Webhooks for ${channel.name}`}>
      <div className="manager-row"><h3>Webhooks for #{channel.name}</h3><button type="button" onClick={onClose}>Close</button></div>
      <p className="muted">A webhook is a secret URL. Anything that can send an HTTP POST with {'{"content": "text"}'} to it posts a message in this channel under the webhook's name.</p>
      <p className="muted">To notify someone, include their user ID in <code>allowed_mentions</code> and write their @username in the content. Webhooks mention nobody by default.</p>
      {fresh && (
        <div className="webhook-secret" role="status">
          <strong>{fresh.name} is ready.</strong>
          <p className="muted">Copy this URL now. It contains the secret and will not be shown again; anyone with it can post here.</p>
          <input readOnly value={fresh.url} aria-label="Webhook URL" onFocus={(event) => event.currentTarget.select()} />
          <button type="button" onClick={() => void copy()}>{copied ? 'Copied' : 'Copy URL'}</button>
        </div>
      )}
      {webhooks === null ? <p className="muted">Loading…</p> : webhooks.length === 0 ? <p className="muted">No webhooks yet.</p> : webhooks.map((webhook) => (
        <div className="manager-row" key={webhook.id}>
          <span>{webhook.name}<small> · {webhook.last_used_at ? `last used ${new Date(webhook.last_used_at).toLocaleString()}` : 'never used'}</small></span>
          <button type="button" onClick={() => void rotate(webhook)} aria-label={`Rotate webhook ${webhook.name}`}>Rotate URL</button>
          <button type="button" onClick={() => void remove(webhook)} aria-label={`Delete webhook ${webhook.name}`}>Delete</button>
        </div>
      ))}
      <button type="button" className="outline-button" onClick={() => void create()}>New webhook</button>
    </section>
  )
}
