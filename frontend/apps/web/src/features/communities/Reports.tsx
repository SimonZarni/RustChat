import { useEffect, useRef, useState, type FormEvent } from 'react'
import { Dialog } from '../../components/Dialog'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'
import type { User } from '../../types'

type Report = { id: string; reporter_id: string | null; target_user_id: string | null; target_message_id: string | null; target_kind: string; target_username: string | null; channel_name: string | null; message_content: string | null; evidence_content?: string | null; reason: string; created_at: string; resolved_at?: string | null; resolution?: string | null }

export function ReportMemberDialog({ communityId, userId, onClose, onError, onSubmitted }: { communityId: string; userId: string; onClose: () => void; onError: (message: string) => void; onSubmitted?: () => void }) {
  const [members, setMembers] = useState<User[]>([])
  const [target, setTarget] = useState('')
  const [reason, setReason] = useState('')
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    let alive = true
    api<{ members: User[] }>(`/api/v1/communities/${communityId}/members`).then(({ members: list }) => { if (alive) setMembers(list.filter((m) => m.id !== userId)) }).catch((cause: unknown) => { if (alive) onError(errorMessage(cause, 'Could not load members')) })
    return () => { alive = false }
  }, [communityId, userId, onError])
  async function submit(event: FormEvent) {
    event.preventDefault()
    if (!target || !reason.trim() || busy) return
    setBusy(true)
    try { await api(`/api/v1/communities/${communityId}/reports`, { method: 'POST', body: JSON.stringify({ target_user_id: target, reason }) }); onSubmitted?.(); onClose() }
    catch (cause) { onError(errorMessage(cause, 'Could not submit report')) }
    finally { setBusy(false) }
  }
  return <Dialog titleId="report-member-title" closeLabel="Close report" onClose={onClose}><h2 id="report-member-title">Report a member</h2><form className="stack-form" onSubmit={(event) => void submit(event)}><label>Member<select required value={target} onChange={(event) => setTarget(event.target.value)}><option value="">Choose a member</option>{members.map((member) => <option key={member.id} value={member.id}>{member.username}</option>)}</select></label><label>Reason<textarea required maxLength={1000} value={reason} onChange={(event) => setReason(event.target.value)} /></label><button className="primary-button" disabled={busy}>Submit report</button></form></Dialog>
}

export function ReportsPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [reports, setReports] = useState<Report[] | null>(null)
  const [status, setStatus] = useState('open')
  const [kind, setKind] = useState('all')
  const [cursor, setCursor] = useState<string | null>(null)
  const [selected, setSelected] = useState<string[]>([])
  const [busy, setBusy] = useState(false)
  const generation = useRef(0)
  const dialogs = useDialogs()
  async function load(nextStatus = status, nextKind = kind, after: string | null = null) {
    const request = ++generation.current
    setBusy(true)
    try {
      const params = new URLSearchParams({ status: nextStatus, kind: nextKind, limit: '50' })
      if (after) params.set('after', after)
      const result = await api<{ reports: Report[]; next_cursor?: string | null }>(`/api/v1/communities/${communityId}/reports?${params}`)
      if (request !== generation.current) return
      setReports((current) => after ? [...(current ?? []), ...result.reports.filter((report) => !(current ?? []).some((item) => item.id === report.id))] : result.reports)
      setCursor(result.next_cursor ?? null)
      if (!after) setSelected([])
    } catch (cause) { if (request === generation.current) onError(errorMessage(cause, 'Could not load reports')) }
    finally { if (request === generation.current) setBusy(false) }
  }
  async function resolve(report: Report) {
    const resolution = await dialogs.prompt({ title: 'Resolve report', label: 'Resolution', multiline: true, maxLength: 1000, confirmLabel: 'Resolve' })
    if (!resolution?.trim()) return
    try { await api(`/api/v1/communities/${communityId}/reports/${report.id}/resolve`, { method: 'POST', body: JSON.stringify({ resolution }) }); await load() }
    catch (cause) { onError(errorMessage(cause, 'Could not resolve report')) }
  }
  async function resolveSelected() {
    if (!selected.length || busy) return
    const resolution = await dialogs.prompt({ title: `Resolve ${selected.length} reports`, label: 'Resolution for all selected reports', multiline: true, maxLength: 1000, confirmLabel: 'Resolve reports' })
    if (!resolution?.trim()) return
    setBusy(true)
    try { await api(`/api/v1/communities/${communityId}/reports/bulk-resolve`, { method: 'POST', body: JSON.stringify({ report_ids: selected, resolution }) }); await load() }
    catch { onError('Could not resolve the selected reports. They may have changed; refresh and try again.'); setBusy(false) }
  }
  return <section className="manager-section"><h3>Reports</h3><p>Message snapshots are available for 90 days to reviewers who can read the channel. Backup retention may differ.</p>
    <label>Report status<select disabled={busy} value={status} onChange={(event) => { const value = event.target.value; setStatus(value); setSelected([]); if (reports !== null) { setReports(null); setCursor(null); void load(value, kind) } }}><option value="open">Open</option><option value="resolved">Resolved</option><option value="all">All</option></select></label>
    <label>Report type<select disabled={busy} value={kind} onChange={(event) => { const value = event.target.value; setKind(value); setSelected([]); if (reports !== null) { setReports(null); setCursor(null); void load(status, value) } }}><option value="all">All types</option><option value="user">Member</option><option value="message">Message</option></select></label>
    <button type="button" className="outline-button" disabled={busy} onClick={() => void load()}>{reports ? 'Refresh reports' : 'Load reports'}</button>
    {reports && reports.length === 0 && <p>{status === 'open' ? 'No open reports.' : 'No reports found.'}</p>}
    {selected.length > 0 && <button type="button" disabled={busy} onClick={() => void resolveSelected()}>Resolve selected ({selected.length})</button>}
    {reports?.map((report) => <article key={report.id}>
      {!report.resolved_at && <label><input type="checkbox" aria-label={`Select report ${report.id}`} checked={selected.includes(report.id)} disabled={busy || (selected.length >= 50 && !selected.includes(report.id))} onChange={(event) => { const checked = event.currentTarget.checked; setSelected((current) => checked ? [...current, report.id] : current.filter((id) => id !== report.id)) }} /> Select report</label>}
      <p><strong>{report.target_kind === 'message' ? 'Message' : 'Member'} report</strong> - {new Date(report.created_at).toLocaleString()} - {report.resolved_at ? 'Resolved' : 'Open'}</p>
      <p>Target: {report.target_username ?? report.target_message_id ?? report.target_user_id ?? 'Removed'}</p>{report.channel_name && <p>Channel: #{report.channel_name}</p>}{report.evidence_content != null ? <><p>Message when reported:</p><blockquote>{report.evidence_content}</blockquote></> : report.message_content && <><p>Current message (no snapshot available):</p><blockquote>{report.message_content}</blockquote></>}<p>Reported by: {report.reporter_id ?? 'Removed account'}</p><p>{report.reason}</p>
      {report.resolved_at ? <p>Resolution: {report.resolution}</p> : <button type="button" disabled={busy} onClick={() => void resolve(report)}>Resolve report</button>}
    </article>)}
    {cursor && <button type="button" className="outline-button" disabled={busy} onClick={() => void load(status, kind, cursor)}>{busy ? 'Loading...' : 'Load more reports'}</button>}
  </section>
}
