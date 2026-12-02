import { useState, type FormEvent } from 'react'
import { api, errorMessage } from '../../lib/api'

type Controls = { join_limit: number; pause_seconds: number; paused_until: string | null }

export function JoinControlsPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [controls, setControls] = useState<Controls | null>(null)
  const [busy, setBusy] = useState(false)
  const [status, setStatus] = useState('')
  const path = `/api/v1/communities/${communityId}/join-controls`
  async function load() {
    setBusy(true)
    try { setControls(await api<Controls>(path)) }
    catch (cause) { onError(errorMessage(cause, 'Could not load join controls')) }
    finally { setBusy(false) }
  }
  async function save(event: FormEvent) {
    event.preventDefault()
    if (!controls || busy) return
    setBusy(true)
    try {
      await api(path, { method: 'PUT', body: JSON.stringify({ join_limit: controls.join_limit, pause_seconds: controls.pause_seconds }) })
      setControls({ ...controls, paused_until: null })
      setStatus('Join controls saved; any active pause was cleared.')
    } catch (cause) { onError(errorMessage(cause, 'Could not save join controls')) }
    finally { setBusy(false) }
  }
  return <section className="manager-section"><h3>Join protection</h3><p>Pause new joins when the limit per minute is exceeded. Set the limit to zero to disable protection.</p>
    {!controls ? <button type="button" disabled={busy} onClick={() => void load()}>Configure join protection</button> : <form onSubmit={(event) => void save(event)}>
      <label>Joins per minute<input type="number" min={0} max={600} required value={controls.join_limit} onChange={(event) => setControls({ ...controls, join_limit: Number(event.target.value) })} /></label>
      <label>Pause duration in seconds<input type="number" min={60} max={86400} required value={controls.pause_seconds} onChange={(event) => setControls({ ...controls, pause_seconds: Number(event.target.value) })} /></label>
      {controls.paused_until && <p>Most recent pause ends or ended at {new Date(controls.paused_until).toLocaleString()}. Saving clears the pause.</p>}
      <button disabled={busy} type="submit">Save join protection</button>
    </form>}{status && <p role="status">{status}</p>}</section>
}
