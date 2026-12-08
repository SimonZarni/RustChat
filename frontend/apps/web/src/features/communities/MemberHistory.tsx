import { useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'

type Entry = { id: string; event_type: string; created_at: string; details: Record<string, unknown>; actor_username?: string | null }
const labels: Record<string, string> = { 'report.created': 'Report filed', 'report.resolved': 'Report resolved', 'member.banned': 'Member banned', 'member.unbanned': 'Ban removed', 'member.timed_out': 'Timeout applied', 'member.timeout_cleared': 'Timeout removed', 'member.removed': 'Member removed', 'escalation.dismissed': 'Timeout suggestion dismissed', 'spam.message_blocked': 'Message blocked by spam controls' }

/** The start of a local calendar day, optionally shifted, as an RFC 3339 instant. */
function dayStart(day: string, addDays = 0): string {
  const date = new Date(`${day}T00:00:00`)
  date.setDate(date.getDate() + addDays)
  return date.toISOString()
}

export function MemberHistory({ communityId, memberId, onError }: { communityId: string; memberId: string; onError: (message: string) => void }) {
  const [category, setCategory] = useState('all')
  const [from, setFrom] = useState('')
  const [to, setTo] = useState('')
  const [entries, setEntries] = useState<Entry[] | null>(null)
  const [cursor, setCursor] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // Bumped when a filter changes so an in-flight response for old filters is dropped.
  const generation = useRef(0)
  const invalidRange = Boolean(from && to && from > to)

  function changeFilter(apply: () => void) {
    generation.current++
    apply()
    setEntries(null); setCursor(null); setBusy(false)
  }

  async function load(before?: string) {
    const request = ++generation.current
    setBusy(true)
    try {
      const params = new URLSearchParams()
      if (category !== 'all') params.set('category', category)
      if (from) params.set('since', dayStart(from))
      if (to) params.set('until', dayStart(to, 1))
      if (before) params.set('before', before)
      const query = params.size ? `?${params}` : ''
      const result = await api<{ entries: Entry[]; next_cursor: string | null }>(`/api/v1/communities/${communityId}/members/${memberId}/moderation-history${query}`)
      if (generation.current !== request) return
      setEntries((current) => before ? [...(current ?? []), ...result.entries] : result.entries)
      setCursor(result.next_cursor)
    } catch (cause) { if (generation.current === request) onError(errorMessage(cause, 'Could not load moderation history')) }
    finally { if (generation.current === request) setBusy(false) }
  }

  return <>
    <h4>History</h4>
    <label>Event type<select value={category} onChange={(event) => changeFilter(() => setCategory(event.target.value))}>
      <option value="all">All events</option>
      <option value="reports">Reports</option>
      <option value="bans">Bans</option>
      <option value="timeouts">Timeouts</option>
      <option value="removals">Removals</option>
      <option value="spam">Spam blocks</option>
    </select></label>
    <label>From date<input type="date" value={from} onChange={(event) => changeFilter(() => setFrom(event.target.value))} /></label>
    <label>To date<input type="date" value={to} onChange={(event) => changeFilter(() => setTo(event.target.value))} /></label>
    {invalidRange && <p role="alert">The from date is after the to date.</p>}
    <button type="button" disabled={busy || invalidRange} onClick={() => void load()}>{busy ? 'Loading…' : 'Load history'}</button>
    {entries && (entries.length ? <ol aria-label="Moderation history">{entries.map((entry) => <li key={entry.id}>
      <span>{labels[entry.event_type] ?? entry.event_type}</span>
      {entry.actor_username && <span> by {entry.actor_username}</span>}
      {entry.event_type === 'spam.message_blocked' && <span> · {String(entry.details.reason ?? 'spam controls')} · {String(entry.details.count ?? 1)} attempts</span>}
      {typeof entry.details.resolution === 'string' && <span> · {entry.details.resolution}</span>}
      {' '}<time dateTime={entry.created_at}>{new Date(entry.created_at).toLocaleString()}</time>
    </li>)}</ol> : <p>No moderation history found.</p>)}
    {cursor && <button type="button" disabled={busy} onClick={() => void load(cursor)}>Load more history</button>}
  </>
}
