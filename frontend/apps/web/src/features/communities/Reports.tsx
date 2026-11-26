import { useEffect, useState, type FormEvent } from 'react'
import { Dialog } from '../../components/Dialog'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'
import type { User } from '../../types'

type Report = { id: string; reporter_id: string | null; target_user_id: string | null; target_message_id: string | null; target_kind: string; target_username: string | null; channel_name: string | null; message_content: string | null; reason: string; created_at: string }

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
  const dialogs = useDialogs()
  async function load() {
    try { const result = await api<{ reports: Report[] }>(`/api/v1/communities/${communityId}/reports`); setReports(result.reports) }
    catch (cause) { onError(errorMessage(cause, 'Could not load reports')) }
  }
  async function resolve(report: Report) {
    const resolution = await dialogs.prompt({ title: 'Resolve report', label: 'Resolution', multiline: true, maxLength: 1000, confirmLabel: 'Resolve' })
    if (!resolution?.trim()) return
    try { await api(`/api/v1/communities/${communityId}/reports/${report.id}/resolve`, { method: 'POST', body: JSON.stringify({ resolution }) }); await load() }
    catch (cause) { onError(errorMessage(cause, 'Could not resolve report')) }
  }
  return <section className="manager-section"><h3>Open reports</h3><button type="button" className="outline-button" onClick={() => void load()}>{reports ? 'Refresh reports' : 'Load reports'}</button>{reports && reports.length === 0 && <p>No open reports.</p>}{reports?.map((report) => <article key={report.id}><p><strong>{report.target_kind === 'message' ? 'Message' : 'Member'} report</strong> · {new Date(report.created_at).toLocaleString()}</p><p>Target: {report.target_username ?? report.target_message_id ?? report.target_user_id ?? 'Removed'}</p>{report.channel_name && <p>Channel: #{report.channel_name}</p>}{report.message_content && <blockquote>{report.message_content}</blockquote>}<p>Reported by: {report.reporter_id ?? 'Removed account'}</p><p>{report.reason}</p><button type="button" onClick={() => void resolve(report)}>Resolve report</button></article>)}</section>
}
