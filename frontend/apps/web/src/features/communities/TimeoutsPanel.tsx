import { useState, type FormEvent } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'

type Timeout = { user_id: string; username: string; expires_at: string }

export function TimeoutsPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [timeouts, setTimeouts] = useState<Timeout[] | null>(null)
  const [search, setSearch] = useState('')
  const [withinHours, setWithinHours] = useState('')
  const [applied, setApplied] = useState({ search: '', withinHours: '' })
  const [cursor, setCursor] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const dialogs = useDialogs()
  async function load(filter = applied, after: string | null = null) {
    setBusy(true)
    try {
      const params = new URLSearchParams({ search: filter.search, limit: '50' })
      if (filter.withinHours) params.set('within_hours', filter.withinHours)
      if (after) params.set('after', after)
      const result = await api<{ timeouts: Timeout[]; next_cursor?: string | null }>(`/api/v1/communities/${communityId}/timeouts?${params}`)
      setTimeouts((current) => after ? [...(current ?? []), ...result.timeouts.filter((timeout) => !(current ?? []).some((item) => item.user_id === timeout.user_id))] : result.timeouts)
      setCursor(result.next_cursor ?? null)
    }
    catch (cause) { onError(errorMessage(cause, 'Could not load timeouts')) }
    finally { setBusy(false) }
  }
  function filter(event: FormEvent) {
    event.preventDefault()
    const next = { search: search.trim(), withinHours }
    setApplied(next)
    setTimeouts(null)
    setCursor(null)
    void load(next)
  }
  async function clear(timeout: Timeout) {
    if (!await dialogs.confirm({ title: `Remove ${timeout.username}'s timeout?`, confirmLabel: 'Remove timeout' })) return
    try { await api(`/api/v1/communities/${communityId}/timeouts/${timeout.user_id}`, { method: 'DELETE' }); setTimeouts((current) => current?.filter((item) => item.user_id !== timeout.user_id) ?? null) }
    catch (cause) { onError(errorMessage(cause, 'Could not remove timeout')) }
  }
  return <section className="manager-section"><h3>Timed-out members</h3><form onSubmit={filter}><label>Find timed-out member<input value={search} disabled={busy} maxLength={64} onChange={(event) => setSearch(event.target.value)} /></label><label>Expires within<select value={withinHours} disabled={busy} onChange={(event) => setWithinHours(event.target.value)}><option value="">Any time</option><option value="24">24 hours</option><option value="168">7 days</option></select></label><button type="submit" disabled={busy}>{timeouts ? 'Apply timeout filters' : 'Load timeouts'}</button></form>{timeouts && <button type="button" disabled={busy} onClick={() => void load()}>Refresh timeouts</button>}{timeouts?.length === 0 && <p>No active timeouts.</p>}{timeouts?.map((timeout) => <div className="manager-row" key={timeout.user_id}><span>{timeout.username} · Until {new Date(timeout.expires_at).toLocaleString()}</span><button type="button" disabled={busy} onClick={() => void clear(timeout)} aria-label={`Remove timeout for ${timeout.username}`}>Remove timeout</button></div>)}{cursor && <button type="button" disabled={busy} onClick={() => void load(applied, cursor)}>Load more timeouts</button>}</section>
}
