import { useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { Subject } from './moderationSubject'
import { statusSuffix } from './moderationSubject'

type Row = Subject & { open_reports: number; resolved_reports: number; reporters: number; blocked_attempts: number; timeouts: number; bans: number; removals: number; last_event_at: string }
type Page = { members: Row[]; minimum_events: number; next_cursor: string | null }

const plural = (count: number, word: string, many = `${word}s`) => `${count} ${count === 1 ? word : many}`

/** Only the counts that are above zero, in plain words. */
function describe(row: Row): string {
  const reports = row.open_reports + row.resolved_reports
  return [
    reports && `${plural(reports, 'report')} (${row.open_reports} open) from ${plural(row.reporters, 'person', 'people')}`,
    row.blocked_attempts && plural(row.blocked_attempts, 'blocked message'),
    row.timeouts && plural(row.timeouts, 'timeout'),
    row.bans && plural(row.bans, 'ban'),
    row.removals && plural(row.removals, 'removal'),
  ].filter(Boolean).join(' · ')
}

export function RepeatOffenders({ communityId, onSelect, onError }: { communityId: string; onSelect: (member: Subject) => void; onError: (message: string) => void }) {
  const [days, setDays] = useState('30')
  const [rows, setRows] = useState<Row[] | null>(null)
  const [minimum, setMinimum] = useState(3)
  const [cursor, setCursor] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // Bumped when the period changes so an answer for the old period is dropped.
  const generation = useRef(0)

  async function load(before?: string) {
    const request = ++generation.current
    setBusy(true)
    try {
      const params = new URLSearchParams({ days })
      if (before) params.set('before', before)
      const page = await api<Page>(`/api/v1/communities/${communityId}/moderation/repeat-offenders?${params}`)
      if (generation.current !== request) return
      setRows((current) => before ? [...(current ?? []), ...page.members.filter((row) => !current?.some((old) => old.id === row.id))] : page.members)
      setMinimum(page.minimum_events)
      setCursor(page.next_cursor)
    } catch (cause) { if (generation.current === request) onError(errorMessage(cause, 'Could not load repeat problems')) }
    finally { if (generation.current === request) setBusy(false) }
  }

  return <div className="moderation-record">
    <h4>Repeat problems</h4>
    <label>Period<select value={days} onChange={(event) => { generation.current++; setDays(event.target.value); setRows(null); setCursor(null); setBusy(false) }}>
      <option value="7">Last 7 days</option>
      <option value="30">Last 30 days</option>
      <option value="90">Last 90 days</option>
    </select></label>
    <button type="button" disabled={busy} onClick={() => void load()}>{busy ? 'Loading…' : 'Show repeat problems'}</button>
    {rows && (rows.length ? <>
      <p>Members with at least {minimum} events. Reports are complaints, not findings; check the history before acting.</p>
      <ul aria-label="Members with repeat problems">{rows.map((row) => <li key={row.id}>
        <button type="button" onClick={() => onSelect({ id: row.id, username: row.username, status: row.status })}>Review {row.username}{statusSuffix(row)}</button>
        <p>{describe(row)}</p>
        <p>Latest <time dateTime={row.last_event_at}>{new Date(row.last_event_at).toLocaleString()}</time></p>
      </li>)}</ul>
    </> : <p>No members with repeat problems in this period.</p>)}
    {cursor && <button type="button" disabled={busy} onClick={() => void load(cursor)}>More members with repeat problems</button>}
  </div>
}
