import { useState } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'

type Timeout = { user_id: string; username: string; expires_at: string }

export function TimeoutsPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [timeouts, setTimeouts] = useState<Timeout[] | null>(null)
  const dialogs = useDialogs()
  async function load() {
    try { const result = await api<{ timeouts: Timeout[] }>(`/api/v1/communities/${communityId}/timeouts`); setTimeouts(result.timeouts) }
    catch (cause) { onError(errorMessage(cause, 'Could not load timeouts')) }
  }
  async function clear(timeout: Timeout) {
    if (!await dialogs.confirm({ title: `Remove ${timeout.username}'s timeout?`, confirmLabel: 'Remove timeout' })) return
    try { await api(`/api/v1/communities/${communityId}/timeouts/${timeout.user_id}`, { method: 'DELETE' }); setTimeouts((current) => current?.filter((item) => item.user_id !== timeout.user_id) ?? null) }
    catch (cause) { onError(errorMessage(cause, 'Could not remove timeout')) }
  }
  return <section className="manager-section"><h3>Timed-out members</h3><button type="button" className="outline-button" onClick={() => void load()}>{timeouts ? 'Refresh timeouts' : 'Load timeouts'}</button>{timeouts?.length === 0 && <p>No active timeouts.</p>}{timeouts?.map((timeout) => <div className="manager-row" key={timeout.user_id}><span>{timeout.username} · Until {new Date(timeout.expires_at).toLocaleString()}</span><button type="button" onClick={() => void clear(timeout)} aria-label={`Remove timeout for ${timeout.username}`}>Remove timeout</button></div>)}</section>
}
