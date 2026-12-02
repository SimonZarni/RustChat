import { useState, type FormEvent } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'

type Ban = { user_id: string; username: string; created_at: string; expires_at: string | null }

export function BansPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [bans, setBans] = useState<Ban[] | null>(null)
  const [kind, setKind] = useState('all')
  const [search, setSearch] = useState('')
  const [applied, setApplied] = useState({ kind: 'all', search: '' })
  const [cursor, setCursor] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const dialogs = useDialogs()
  async function load(filter = applied, after: string | null = null) {
    setBusy(true)
    try {
      const params = new URLSearchParams({ kind: filter.kind, search: filter.search, limit: '50' })
      if (after) params.set('after', after)
      const result = await api<{ bans: Ban[]; next_cursor?: string | null }>(`/api/v1/communities/${communityId}/bans?${params}`)
      setBans((current) => after ? [...(current ?? []), ...result.bans.filter((ban) => !(current ?? []).some((item) => item.user_id === ban.user_id))] : result.bans)
      setCursor(result.next_cursor ?? null)
    }
    catch (cause) { onError(errorMessage(cause, 'Could not load bans')) }
    finally { setBusy(false) }
  }
  function filter(event: FormEvent) {
    event.preventDefault()
    const next = { kind, search: search.trim() }
    setApplied(next)
    setBans(null)
    setCursor(null)
    void load(next)
  }
  async function unban(ban: Ban) {
    if (!await dialogs.confirm({ title: `Unban ${ban.username}?`, detail: 'They can rejoin with a valid invitation.', confirmLabel: 'Unban' })) return
    try { await api(`/api/v1/communities/${communityId}/bans/${ban.user_id}`, { method: 'DELETE' }); setBans((current) => current?.filter((item) => item.user_id !== ban.user_id) ?? null) }
    catch (cause) { onError(errorMessage(cause, 'Could not unban member')) }
  }
  return <section className="manager-section"><h3>Banned members</h3><form onSubmit={filter}><label>Ban type<select value={kind} disabled={busy} onChange={(event) => setKind(event.target.value)}><option value="all">All active bans</option><option value="permanent">Permanent</option><option value="temporary">Temporary</option></select></label><label>Find banned member<input value={search} disabled={busy} maxLength={64} onChange={(event) => setSearch(event.target.value)} /></label><button type="submit" disabled={busy}>{bans ? 'Apply ban filters' : 'Load bans'}</button></form>{bans && <button type="button" disabled={busy} onClick={() => void load()}>Refresh bans</button>}{bans?.length === 0 && <p>No active bans.</p>}{bans?.map((ban) => <div className="manager-row" key={ban.user_id}><span>{ban.username} · {ban.expires_at ? `Until ${new Date(ban.expires_at).toLocaleString()}` : 'Permanent'}</span><button type="button" disabled={busy} onClick={() => void unban(ban)} aria-label={`Unban ${ban.username}`}>Unban</button></div>)}{cursor && <button type="button" disabled={busy} onClick={() => void load(applied, cursor)}>Load more bans</button>}</section>
}
