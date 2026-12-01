import { useState, type FormEvent } from 'react'
import { api, errorMessage } from '../../lib/api'
type Settings = { message_limit: number; new_member_limit: number; new_member_hours: number; mention_limit: number; duplicate_limit: number }
const fields: { key: keyof Settings; label: string; max: number; min: number }[] = [
  { key: 'message_limit', label: 'Messages per member per minute (0 disables)', min: 0, max: 600 },
  { key: 'new_member_limit', label: 'Messages per new member per minute (0 uses regular limit)', min: 0, max: 600 },
  { key: 'new_member_hours', label: 'New member period in hours', min: 1, max: 720 },
  { key: 'mention_limit', label: 'Distinct mentions per message (0 disables)', min: 0, max: 100 },
  { key: 'duplicate_limit', label: 'Identical messages per minute (0 disables)', min: 0, max: 100 },
]
export function SpamControlsPanel({ communityId, onError }: { communityId: string; onError: (message: string) => void }) {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [status, setStatus] = useState('')
  const path = `/api/v1/communities/${communityId}/spam-settings`
  async function load() { try { setSettings(await api<Settings>(path)) } catch (cause) { onError(errorMessage(cause, 'Could not load spam controls')) } }
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!settings || fields.some(({ key, min, max }) => !Number.isInteger(settings[key]) || settings[key] < min || settings[key] > max) || (settings.message_limit > 0 && settings.new_member_limit > settings.message_limit)) { onError('Check the limits; the new member limit cannot exceed the regular limit.'); return }
    try { await api(path, { method: 'PUT', body: JSON.stringify(settings) }); setStatus('Spam controls saved.') } catch (cause) { onError(errorMessage(cause, 'Could not save spam controls')) }
  }
  return <section className="manager-section"><h3>Spam controls</h3><p>Limits apply across text channels and thread replies in this community.</p>{!settings ? <button type="button" onClick={() => void load()}>Configure spam controls</button> : <form onSubmit={(event) => void save(event)}>{fields.map(({ key, label, min, max }) => <label key={key}>{label}<input type="number" required min={min} max={max} value={settings[key]} onChange={(event) => setSettings({ ...settings, [key]: Number(event.target.value) })} /></label>)}<button type="submit">Save spam controls</button></form>}{status && <p role="status">{status}</p>}</section>
}
