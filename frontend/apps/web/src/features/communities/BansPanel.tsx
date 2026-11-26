import { useState } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'

type Ban = { user_id: string; username: string; created_at: string; expires_at: string | null }

export function BansPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [bans, setBans] = useState<Ban[] | null>(null)
  const dialogs = useDialogs()
  async function load() {
    try { const result = await api<{ bans: Ban[] }>(`/api/v1/communities/${communityId}/bans`); setBans(result.bans) }
    catch (cause) { onError(errorMessage(cause, 'Could not load bans')) }
  }
  async function unban(ban: Ban) {
    if (!await dialogs.confirm({ title: `Unban ${ban.username}?`, detail: 'They can rejoin with a valid invitation.', confirmLabel: 'Unban' })) return
    try { await api(`/api/v1/communities/${communityId}/bans/${ban.user_id}`, { method: 'DELETE' }); setBans((current) => current?.filter((item) => item.user_id !== ban.user_id) ?? null) }
    catch (cause) { onError(errorMessage(cause, 'Could not unban member')) }
  }
  return <section className="manager-section"><h3>Banned members</h3><button type="button" className="outline-button" onClick={() => void load()}>{bans ? 'Refresh bans' : 'Load bans'}</button>{bans?.length === 0 && <p>No active bans.</p>}{bans?.map((ban) => <div className="manager-row" key={ban.user_id}><span>{ban.username} · {ban.expires_at ? `Until ${new Date(ban.expires_at).toLocaleString()}` : 'Permanent'}</span><button type="button" onClick={() => void unban(ban)} aria-label={`Unban ${ban.username}`}>Unban</button></div>)}</section>
}
