import { useState } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'
import type { Subject } from './moderationSubject'

type Suggestion = { id: string; username: string; block_records: number; blocked_attempts: number; last_blocked_at: string }
type Result = { enabled: boolean; window_hours: number; timeout_minutes: number; members: Suggestion[] }

const plural = (count: number, word: string) => `${count} ${word}${count === 1 ? '' : 's'}`
function duration(minutes: number): string {
  if (minutes % 1440 === 0) return plural(minutes / 1440, 'day')
  if (minutes % 60 === 0) return plural(minutes / 60, 'hour')
  return plural(minutes, 'minute')
}

/** Suggested timeouts after repeated spam blocks. A moderator applies or dismisses each one. */
export function EscalationSuggestions({ communityId, onSelect, onError }: { communityId: string; onSelect: (member: Subject) => void; onError: (message: string) => void }) {
  const dialogs = useDialogs()
  const [result, setResult] = useState<Result | null>(null)
  const [busy, setBusy] = useState(false)
  const [status, setStatus] = useState('')
  const base = `/api/v1/communities/${communityId}`

  async function load() {
    setBusy(true); setStatus('')
    try { setResult(await api<Result>(`${base}/moderation/suggestions`)) }
    catch (cause) { onError(errorMessage(cause, 'Could not load suggestions')) }
    finally { setBusy(false) }
  }

  async function act(member: Suggestion, run: () => Promise<unknown>, done: string, failed: string) {
    setBusy(true)
    try {
      await run()
      setResult((current) => current && { ...current, members: current.members.filter((item) => item.id !== member.id) })
      setStatus(done)
    } catch (cause) { onError(errorMessage(cause, failed)) }
    finally { setBusy(false) }
  }

  async function timeout(member: Suggestion, minutes: number) {
    if (!await dialogs.confirm({ title: `Time out ${member.username} for ${duration(minutes)}?`, detail: 'They cannot send or edit channel messages until it ends.', confirmLabel: 'Apply timeout' })) return
    await act(member, () => api(`${base}/timeouts/${member.id}`, { method: 'PUT', body: JSON.stringify({ duration_seconds: minutes * 60 }) }), `${member.username} was timed out.`, 'Could not apply the timeout')
  }

  return <div className="moderation-record">
    <h4>Timeout suggestions</h4>
    <button type="button" disabled={busy} onClick={() => void load()}>Check for suggestions</button>
    {status && <p role="status">{status}</p>}
    {result && !result.enabled && <p>Suggestions are off. A community manager can turn them on under Timeout suggestion settings.</p>}
    {result?.enabled && (result.members.length ? <>
      <p>Nothing is applied until you choose to.</p>
      <ul aria-label="Suggested timeouts">{result.members.map((member) => <li key={member.id}>
        <p><strong>{member.username}</strong>: {plural(member.block_records, 'spam block')} ({plural(member.blocked_attempts, 'message')}) in the last {plural(result.window_hours, 'hour')}</p>
        <button type="button" disabled={busy} onClick={() => void timeout(member, result.timeout_minutes)}>Time out {member.username} for {duration(result.timeout_minutes)}</button>{' '}
        <button type="button" disabled={busy} onClick={() => void act(member, () => api(`${base}/moderation/suggestions/${member.id}/dismiss`, { method: 'POST' }), `Suggestion for ${member.username} dismissed.`, 'Could not dismiss the suggestion')}>Dismiss suggestion for {member.username}</button>{' '}
        <button type="button" onClick={() => onSelect({ id: member.id, username: member.username, status: 'member' })}>View record of {member.username}</button>
      </li>)}</ul>
    </> : <p>No suggestions right now.</p>)}
  </div>
}
