import { useState, type FormEvent } from 'react'
import { api, errorMessage } from '../../lib/api'

type Settings = { enabled: boolean; block_threshold: number; window_hours: number; timeout_minutes: number }
const fields: { key: 'block_threshold' | 'window_hours' | 'timeout_minutes'; label: string; min: number; max: number }[] = [
  { key: 'block_threshold', label: 'Spam blocks before suggesting', min: 2, max: 100 },
  { key: 'window_hours', label: 'Counted over this many hours', min: 1, max: 720 },
  { key: 'timeout_minutes', label: 'Suggested timeout in minutes', min: 1, max: 40320 },
]

export function EscalationSettingsPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [status, setStatus] = useState('')
  const path = `/api/v1/communities/${communityId}/escalation-settings`
  async function load() { try { setSettings(await api<Settings>(path)) } catch (cause) { onError(errorMessage(cause, 'Could not load timeout suggestion settings')) } }
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!settings) return
    setStatus('')
    try { await api(path, { method: 'PUT', body: JSON.stringify(settings) }); setStatus('Timeout suggestion settings saved.') } catch (cause) { onError(errorMessage(cause, 'Could not save timeout suggestion settings')) }
  }
  return <section className="manager-section"><h3>Timeout suggestion settings</h3>
    <p>Suggests a timeout to moderators after repeated spam blocks. It never applies one itself, and needs spam controls turned on to have anything to count.</p>
    {!settings ? <button type="button" onClick={() => void load()}>Configure suggestions</button> : <form className="stack-form" onSubmit={(event) => void save(event)}>
      <label className="inline-check"><input type="checkbox" checked={settings.enabled} onChange={(event) => setSettings({ ...settings, enabled: event.target.checked })} /> Suggest timeouts to moderators</label>
      {fields.map(({ key, label, min, max }) => <label key={key}>{label}<input type="number" required min={min} max={max} step={1} value={settings[key]} onChange={(event) => setSettings({ ...settings, [key]: Number(event.target.value) })} /></label>)}
      <button type="submit">Save suggestion settings</button>
    </form>}
    {status && <p role="status">{status}</p>}
  </section>
}
