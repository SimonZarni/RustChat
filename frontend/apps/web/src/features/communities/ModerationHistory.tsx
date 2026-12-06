import { useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { User } from '../../types'
import { MemberPicker } from './MemberPicker'

type Entry = { id: string; event_type: string; created_at: string; details: Record<string, unknown> }
const labels: Record<string, string> = { 'report.created': 'Report filed', 'report.resolved': 'Report resolved', 'member.banned': 'Member banned', 'member.unbanned': 'Ban removed', 'member.timed_out': 'Timeout applied', 'member.timeout_cleared': 'Timeout removed', 'member.removed': 'Member removed', 'spam.message_blocked': 'Message blocked by spam controls' }
export function ModerationHistory({ communityId, members, onError, searchable = false }: { communityId: string; members: User[]; onError: (message: string) => void; searchable?: boolean }) {
  const [member, setMember] = useState('')
  const [selected, setSelected] = useState<User | null>(null)
  const [entries, setEntries] = useState<Entry[] | null>(null)
  const [cursor, setCursor] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  async function load(before?: string) {
    if (!member.trim() || busy) return
    setBusy(true)
    try {
      const query = before ? `?before=${encodeURIComponent(before)}` : ''
      const result = await api<{ entries: Entry[]; next_cursor: string | null }>(`/api/v1/communities/${communityId}/members/${encodeURIComponent(member.trim())}/moderation-history${query}`)
      setEntries((current) => before ? [...(current ?? []), ...result.entries] : result.entries)
      setCursor(result.next_cursor)
    } catch (cause) { onError(errorMessage(cause, 'Could not load moderation history')) }
    finally { setBusy(false) }
  }
  return <section className="manager-section"><h3>Member moderation history</h3>
    {searchable ? <MemberPicker communityId={communityId} label="Find member for moderation history" selected={selected} onSelect={(item) => { setSelected(item); setMember(item.id); setEntries(null); setCursor(null) }} /> : <label>Current member<select disabled={busy} value={members.some((item) => item.id === member) ? member : ''} onChange={(event) => { setMember(event.target.value); setEntries(null); setCursor(null) }}><option value="">Choose a member</option>{members.map((item) => <option key={item.id} value={item.id}>{item.username}</option>)}</select></label>}
    <label>Member ID<input disabled={busy} value={member} onChange={(event) => { setMember(event.target.value); setSelected(null); setEntries(null); setCursor(null) }} placeholder="Member ID, including former members" /></label>
    <button type="button" disabled={busy || !member.trim()} onClick={() => void load()}>{busy ? 'Loading…' : 'Load history'}</button>
    {entries && (entries.length ? <ol aria-label="Moderation history">{entries.map((entry) => <li key={entry.id}><span>{labels[entry.event_type] ?? entry.event_type}</span>{entry.event_type === 'spam.message_blocked' && <span> · {String(entry.details.reason ?? 'spam controls')} · {String(entry.details.count ?? 1)} attempts</span>} <time dateTime={entry.created_at}>{new Date(entry.created_at).toLocaleString()}</time></li>)}</ol> : <p>No moderation history found.</p>)}
    {cursor && <button type="button" disabled={busy} onClick={() => void load(cursor)}>Load more history</button>}
  </section>
}
