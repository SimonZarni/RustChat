import { useEffect, useState, type FormEvent } from 'react'
import { api, errorMessage } from '../../lib/api'
import { useDialogs } from '../../components/dialogs-context'

type Hook = { id: string; name: string; destination_host: string; events: string[]; enabled: boolean; dropped_events: number }
type Delivery = { id: string; event_type: string; attempts: number; outcome: string | null; last_status: number | null; created_at: string }
const eventLabels: Record<string, string> = { 'message.created': 'New messages', 'member.joined': 'Member joins' }

export function OutgoingWebhooksPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const base = `/api/v1/communities/${communityId}/outgoing-webhooks`
  const [hooks, setHooks] = useState<Hook[] | null>(null)
  const [name, setName] = useState('')
  const [destination, setDestination] = useState('')
  const [events, setEvents] = useState<string[]>(['message.created'])
  const [secret, setSecret] = useState('')
  const [busy, setBusy] = useState(false)
  const [history, setHistory] = useState<{ id: string; rows: Delivery[]; next: string | null } | null>(null)
  const dialogs = useDialogs()
  async function load() { const result = await api<{ webhooks: Hook[] }>(base); setHooks(result.webhooks) }
  useEffect(() => {
    let active = true
    api<{ webhooks: Hook[] }>(base).then((result) => { if (active) setHooks(Array.isArray(result.webhooks) ? result.webhooks : null) }).catch(() => { if (active) setHooks(null) })
    return () => { active = false }
  }, [base])
  async function create(event: FormEvent) {
    event.preventDefault(); if (!events.length || busy) return
    setBusy(true)
    try {
      const created = await api<{ webhook: Hook; secret: string }>(base, { method: 'POST', body: JSON.stringify({ name, destination, events }) })
      setHooks((current) => [...(current ?? []), created.webhook]); setSecret(created.secret); setDestination(''); setName('')
    } catch (cause) { onError(errorMessage(cause, 'Could not create outgoing webhook')) }
    finally { setBusy(false) }
  }
  async function update(hook: Hook, next: Partial<Pick<Hook, 'enabled' | 'events'>>) {
    const enabled = next.enabled ?? hook.enabled; const selected = next.events ?? hook.events
    if (!selected.length) return
    setBusy(true)
    try { await api(`${base}/${hook.id}`, { method: 'PUT', body: JSON.stringify({ enabled, events: selected }) }); await load() }
    catch (cause) { onError(errorMessage(cause, 'Could not update outgoing webhook')) }
    finally { setBusy(false) }
  }
  async function remove(hook: Hook) {
    if (!await dialogs.confirm({ title: `Delete ${hook.name}?`, detail: 'Its delivery history will also be removed.', confirmLabel: 'Delete webhook', danger: true })) return
    setBusy(true)
    try { await api(`${base}/${hook.id}`, { method: 'DELETE' }); setHooks((current) => current?.filter((item) => item.id !== hook.id) ?? null); setHistory(null) }
    catch (cause) { onError(errorMessage(cause, 'Could not delete outgoing webhook')) }
    finally { setBusy(false) }
  }
  async function showHistory(hook: Hook, cursor?: string) {
    try {
      const result = await api<{ deliveries: Delivery[]; next_cursor: string | null }>(`${base}/${hook.id}/deliveries${cursor ? `?before=${encodeURIComponent(cursor)}` : ''}`)
      setHistory((current) => ({ id: hook.id, rows: cursor && current?.id === hook.id ? [...current.rows, ...result.deliveries] : result.deliveries, next: result.next_cursor }))
    } catch (cause) { onError(errorMessage(cause, 'Could not load delivery history')) }
  }
  return <section className="manager-section" aria-label="Outgoing webhooks"><h3>Outgoing webhooks</h3>
    <p>Send event identifiers to an HTTPS endpoint. Message text is not included. Only public internet destinations are allowed.</p>
    <form className="stack-form" onSubmit={(event) => void create(event)}>
      <label>Name<input required maxLength={80} value={name} onChange={(event) => setName(event.target.value)} /></label>
      <label>HTTPS destination<input required type="url" maxLength={2048} value={destination} onChange={(event) => setDestination(event.target.value)} /></label>
      <fieldset><legend>Events to send</legend>{Object.entries(eventLabels).map(([key, label]) => <label key={key}><input type="checkbox" checked={events.includes(key)} onChange={(event) => setEvents((current) => event.target.checked ? [...current, key] : current.filter((item) => item !== key))} /> {label}</label>)}</fieldset>
      <button type="submit" disabled={busy || !events.length}>Create outgoing webhook</button>
    </form>
    {secret && <div role="status"><p>Copy this signing secret now; it will not be shown again.</p><label>Signing secret<input readOnly value={secret} onFocus={(event) => event.currentTarget.select()} /></label><button type="button" onClick={() => setSecret('')}>Done</button></div>}
    {hooks === null ? <p>Outgoing webhooks are unavailable or not configured.</p> : hooks.length === 0 ? <p>No outgoing webhooks yet.</p> : hooks.map((hook) => <article key={hook.id}><h4>{hook.name}</h4><p>{hook.destination_host} · {hook.enabled ? 'Enabled' : 'Paused'}</p>{hook.dropped_events > 0 && <p role="status">{hook.dropped_events} {hook.dropped_events === 1 ? 'event' : 'events'} dropped while the queue was full.</p>}
      {Object.entries(eventLabels).map(([key, label]) => <label key={key}><input type="checkbox" disabled={busy || (hook.events.length === 1 && hook.events.includes(key))} checked={hook.events.includes(key)} onChange={(event) => void update(hook, { events: event.target.checked ? [...hook.events, key] : hook.events.filter((item) => item !== key) })} /> {label}</label>)}
      <button type="button" disabled={busy} onClick={() => void update(hook, { enabled: !hook.enabled })}>{hook.enabled ? 'Pause' : 'Enable'}</button>
      <button type="button" onClick={() => void showHistory(hook)}>Delivery history</button><button type="button" disabled={busy} onClick={() => void remove(hook)}>Delete</button>
      {history?.id === hook.id && <div aria-label={`Delivery history for ${hook.name}`}><h5>Delivery history</h5>{history.rows.length === 0 ? <p>No deliveries yet.</p> : history.rows.map((row) => <p key={row.id}>{row.event_type} · {row.outcome ?? 'Pending'} · {row.attempts} attempts{row.last_status ? ` · HTTP ${row.last_status}` : ''} · {new Date(row.created_at).toLocaleString()}</p>)}{history.next && <button type="button" onClick={() => void showHistory(hook, history.next!)}>Load earlier deliveries</button>}</div>}
    </article>)}
  </section>
}
