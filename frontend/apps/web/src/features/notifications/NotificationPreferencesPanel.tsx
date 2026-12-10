import { useEffect, useRef, useState } from 'react'
import { api, ApiRequestError, errorMessage } from '../../lib/api'

type Target = { id: string; label: string }
type Preferences = { conversation_id: string; messages_enabled: boolean; mentions_enabled: boolean; muted: boolean; muted_until: string | null }
type Dnd = { enabled: boolean; start_time: string; end_time: string; timezone: string; weekdays: number[] }
type CommunityPrefs = { community_id: string; member_events_enabled: boolean; channel_events_enabled: boolean }

// eslint-disable-next-line max-lines-per-function -- predates the limit
export function NotificationPreferencesPanel({ targets, communities, userId, onError }: { targets: Target[]; communities: { id: string; name: string }[]; userId: string; onError: (message: string) => void }) {
  const [savedNotice, setSavedNotice] = useState('')
  const [allTargets, setAllTargets] = useState(targets)
  const [selected, setSelected] = useState(targets[0]?.id ?? '')
  const [value, setValue] = useState<Preferences | null>(null)
  const [muteChoice, setMuteChoice] = useState('off')
  const [saving, setSaving] = useState(false)
  const [dnd, setDnd] = useState<Dnd>({ enabled: false, start_time: '22:00', end_time: '08:00', timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC', weekdays: [1, 2, 3, 4, 5, 6, 7] })
  const [dndSaving, setDndSaving] = useState(false)
  const [browserEnabled, setBrowserEnabled] = useState(localStorage.getItem('rustchat.browserNotifications') === 'true' && 'Notification' in window && Notification.permission === 'granted')
  const pushStorageKey = `rustchat.pushSubscriptionId:${userId}`
  const [pushEnabled, setPushEnabled] = useState(false)
  const [hasSavedPush, setHasSavedPush] = useState(localStorage.getItem(pushStorageKey) !== null)
  const [deliveryStatus, setDeliveryStatus] = useState('')
  const [deliveryBusy, setDeliveryBusy] = useState(false)
  const deliveryGeneration = useRef(0)
  const [selectedCommunity, setSelectedCommunity] = useState(communities[0]?.id ?? '')
  const [communityPrefs, setCommunityPrefs] = useState<CommunityPrefs | null>(null)
  const [communitySaving, setCommunitySaving] = useState(false)
  useEffect(() => {
    let alive = true
    async function check() {
      const request = ++deliveryGeneration.current
      const browserPermission = 'Notification' in window ? Notification.permission : 'unsupported'
      setBrowserEnabled(localStorage.getItem('rustchat.browserNotifications') === 'true' && browserPermission === 'granted')
      const stored = localStorage.getItem(pushStorageKey)
      setHasSavedPush(Boolean(stored))
      if (!stored) { setPushEnabled(false); return }
      if (browserPermission !== 'granted' || !('serviceWorker' in navigator) || !('PushManager' in window)) {
        setPushEnabled(false)
        setDeliveryStatus('Background alerts need attention: check browser notification permission and support, then enable them again.')
        return
      }
      try {
        const [registration, config] = await Promise.all([
          navigator.serviceWorker.getRegistration('/'),
          api<{ enabled: boolean; public_key: string | null }>('/api/v1/notifications/push-config'),
        ])
        const subscription = await registration?.pushManager.getSubscription()
        if (!alive || request !== deliveryGeneration.current) return
        setPushEnabled(Boolean(subscription) && config.enabled && Boolean(config.public_key))
        setDeliveryStatus(!config.enabled || !config.public_key ? 'Background alerts are not configured on this server. Ask its operator to enable push notifications.' : subscription ? 'Background alerts are enabled in this browser. Delivery also depends on server and browser support.' : 'The browser subscription is missing. Enable background alerts again.')
      } catch {
        if (alive && request === deliveryGeneration.current) { setPushEnabled(false); setDeliveryStatus('Could not verify the browser subscription. Check your browser settings and try again.') }
      }
    }
    void check()
    const recheck = () => { void check() }
    window.addEventListener('focus', recheck)
    window.addEventListener('storage', recheck)
    return () => { alive = false; deliveryGeneration.current += 1; window.removeEventListener('focus', recheck); window.removeEventListener('storage', recheck) }
  }, [pushStorageKey])
  useEffect(() => { api<Dnd>('/api/v1/notifications/dnd-schedule').then(setDnd).catch((cause: unknown) => onError(errorMessage(cause, 'Could not load DND schedule'))) }, [onError])
  useEffect(() => {
    let alive = true
    Promise.all(communities.map(async ({ id, name }) => {
      const result = await api<{ channels: { conversation_id: string; name: string }[] }>(`/api/v1/communities/${id}/channels`)
      return result.channels.map((channel) => ({ id: channel.conversation_id, label: `#${channel.name} · ${name}` }))
    })).then((groups) => {
      if (!alive) return
      const combined = [...targets, ...groups.flat()]
      const unique = [...new Map(combined.map((target) => [target.id, target])).values()]
      setAllTargets(unique)
      setSelected((current) => current || unique[0]?.id || '')
    }).catch((cause: unknown) => { if (alive) onError(errorMessage(cause, 'Could not load channel preferences')) })
    return () => { alive = false }
  }, [targets, communities, onError])
  useEffect(() => {
    if (!selectedCommunity) return
    let alive = true
    api<CommunityPrefs>(`/api/v1/communities/${selectedCommunity}/notification-preferences`).then((result) => { if (alive) setCommunityPrefs(result) }).catch((cause: unknown) => { if (alive) onError(errorMessage(cause, 'Could not load community notification settings')) })
    return () => { alive = false }
  }, [selectedCommunity, onError])
  useEffect(() => {
    if (!selected) return
    let alive = true
    api<Preferences>(`/api/v1/conversations/${selected}/notification-preferences`)
      .then((result) => { if (alive) { setValue(result); setMuteChoice(result.muted ? 'forever' : result.muted_until && new Date(result.muted_until) > new Date() ? 'timed' : 'off') } })
      .catch((cause: unknown) => onError(errorMessage(cause, 'Could not load notification preferences')))
    return () => { alive = false }
  }, [selected, onError])
  async function save() {
    if (!value) return
    setSaving(true)
    const muted = muteChoice === 'forever'
    const mutedUntil = muteChoice === 'timed' ? new Date(Date.now() + 8 * 60 * 60 * 1000).toISOString() : null
    try {
      const result = await api<Preferences>(`/api/v1/conversations/${selected}/notification-preferences`, { method: 'PUT', body: JSON.stringify({ messages_enabled: value.messages_enabled, mentions_enabled: value.mentions_enabled, muted, muted_until: mutedUntil }) })
      setValue(result)
      setSavedNotice('Notification settings saved.')
    } catch (cause) { onError(errorMessage(cause, 'Could not save notification preferences')) }
    finally { setSaving(false) }
  }
  async function saveDnd() {
    setDndSaving(true)
    try {
      setDnd(await api<Dnd>('/api/v1/notifications/dnd-schedule', { method: 'PUT', body: JSON.stringify(dnd) }))
      window.dispatchEvent(new Event('rustchat:dnd-updated'))
      try { localStorage.setItem(`rustchat.dndChanged:${userId}`, String(Date.now())) } catch { /* Other tabs refresh on their next load. */ }
    }
    catch (cause) { onError(errorMessage(cause, 'Could not save DND schedule')) }
    finally { setDndSaving(false) }
  }
  async function saveCommunityPrefs() {
    if (!communityPrefs) return
    setCommunitySaving(true)
    try { setCommunityPrefs(await api<CommunityPrefs>(`/api/v1/communities/${selectedCommunity}/notification-preferences`, { method: 'PUT', body: JSON.stringify({ member_events_enabled: communityPrefs.member_events_enabled, channel_events_enabled: communityPrefs.channel_events_enabled }) })) }
    catch (cause) { onError(errorMessage(cause, 'Could not save community notification settings')) }
    finally { setCommunitySaving(false) }
  }
  async function enableBrowserNotifications() {
    if (browserEnabled) { localStorage.setItem('rustchat.browserNotifications', 'false'); setBrowserEnabled(false); setDeliveryStatus('In-tab alerts are off.'); return }
    if (!('Notification' in window)) { setDeliveryStatus('This browser does not support notifications.'); onError('This browser does not support desktop notifications'); return }
    if (Notification.permission === 'denied') { setDeliveryStatus('Notifications are blocked. Allow them in your browser site settings, then try again.'); return }
    try {
      const result = await Notification.requestPermission()
      const enabled = result === 'granted'
      setBrowserEnabled(enabled)
      localStorage.setItem('rustchat.browserNotifications', String(enabled))
      setDeliveryStatus(enabled ? 'In-tab alerts are enabled while RustChat is open.' : 'Notification permission was not granted. Check browser site settings and try again.')
    } catch { setDeliveryStatus('Could not request notification permission. Check your browser settings and try again.') }
  }
  async function enableBackgroundNotifications() {
    if (deliveryBusy) return
    deliveryGeneration.current += 1
    setDeliveryBusy(true)
    try {
      const config = await api<{ enabled: boolean; public_key: string | null }>('/api/v1/notifications/push-config')
      if (!config.enabled || !config.public_key) { setDeliveryStatus('Background alerts are not configured on this server. Ask its operator to enable push notifications.'); return }
      if (!('Notification' in window) || !('serviceWorker' in navigator) || !('PushManager' in window)) { setDeliveryStatus('This browser does not support background notifications.'); return }
      const permission = await Notification.requestPermission()
      if (permission !== 'granted') { setDeliveryStatus('Notification permission was not granted. Allow notifications in browser site settings and try again.'); return }
      const registration = await navigator.serviceWorker.register('/sw.js')
      let subscription = await registration.pushManager.getSubscription()
      if (!subscription) subscription = await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: decodeVapidKey(config.public_key) })
      const saved = await api<{ id: string }>('/api/v1/notifications/push-subscriptions', { method: 'POST', body: JSON.stringify(subscription.toJSON()) })
      localStorage.setItem(pushStorageKey, saved.id)
      localStorage.removeItem('rustchat.browserNotifications')
      setBrowserEnabled(false)
      setPushEnabled(true)
      setHasSavedPush(true)
      setDeliveryStatus('Background alerts are enabled in this browser. Delivery also depends on server and browser support.')
    } catch (cause) {
      setDeliveryStatus(cause instanceof ApiRequestError && cause.code === 'SOCIAL_CONFLICT'
        ? 'This browser subscription is already used by another account. Disable its background alerts there or use a separate browser profile.'
        : 'Could not enable background alerts. Check your connection and browser settings, then try again.')
    }
    finally { setDeliveryBusy(false) }
  }
  async function disableBackgroundNotifications() {
    if (deliveryBusy) return
    deliveryGeneration.current += 1
    setDeliveryBusy(true)
    const id = localStorage.getItem(pushStorageKey)
    try {
      if (id) {
        try { await api(`/api/v1/notifications/push-subscriptions/${id}`, { method: 'DELETE' }) }
        catch (cause) { if (!(cause instanceof ApiRequestError && cause.status === 404)) throw cause }
      }
      const registration = await navigator.serviceWorker?.getRegistration('/')
      const subscription = await registration?.pushManager.getSubscription()
      const usedByAnotherAccount = Object.keys(localStorage).some((key) => key.startsWith('rustchat.pushSubscriptionId:') && key !== pushStorageKey)
      if (!usedByAnotherAccount) await subscription?.unsubscribe()
      localStorage.removeItem(pushStorageKey)
      setPushEnabled(false)
      setHasSavedPush(false)
      setDeliveryStatus('Background alerts are off for this account.')
    } catch { setDeliveryStatus('Could not disable background alerts. Check your connection and try again.') }
    finally { setDeliveryBusy(false) }
  }
  return <div className="notification-preferences-panel">
    <section className="dnd-settings"><h3>Do not disturb</h3><label className="notification-pref-check"><span>Use a quiet schedule</span><input type="checkbox" checked={dnd.enabled} onChange={(event) => setDnd({ ...dnd, enabled: event.target.checked })} /></label>
      <div className="dnd-fields"><label>From<input type="time" value={dnd.start_time} onChange={(event) => setDnd({ ...dnd, start_time: event.target.value })} /></label><label>Until<input type="time" value={dnd.end_time} onChange={(event) => setDnd({ ...dnd, end_time: event.target.value })} /></label><label>Time zone<input value={dnd.timezone} onChange={(event) => setDnd({ ...dnd, timezone: event.target.value })} /></label></div>
      <div className="dnd-days">{['Mon','Tue','Wed','Thu','Fri','Sat','Sun'].map((day, index) => <label key={day}><input type="checkbox" checked={dnd.weekdays.includes(index + 1)} onChange={(event) => setDnd({ ...dnd, weekdays: event.target.checked ? [...dnd.weekdays, index + 1].sort() : dnd.weekdays.filter((value) => value !== index + 1) })} />{day}</label>)}</div>
      <div className="dialog-actions"><button disabled={dndSaving} onClick={() => void saveDnd()}>{dndSaving ? 'Saving…' : 'Save quiet hours'}</button></div>
    </section>
    <section className="dnd-settings"><h3>Browser and desktop</h3><p>Background alerts can arrive when the app is closed. They require server push support; otherwise use in-tab alerts while RustChat is open.</p><div className="notification-action-row"><button className="secondary-button" disabled={pushEnabled || deliveryBusy} onClick={() => void enableBrowserNotifications()}>{pushEnabled ? 'In-tab alerts included with background alerts' : browserEnabled ? 'Disable in-tab alerts' : 'Enable in-tab alerts'}</button><button className="secondary-button" disabled={deliveryBusy} onClick={() => void (pushEnabled ? disableBackgroundNotifications() : enableBackgroundNotifications())}>{pushEnabled ? 'Disable background alerts' : 'Enable background alerts'}</button>{hasSavedPush && !pushEnabled && <button className="secondary-button" disabled={deliveryBusy} onClick={() => void disableBackgroundNotifications()}>Remove saved background setup</button>}</div>{deliveryStatus && <p role="status">{deliveryStatus}</p>}</section>
    {communities.length > 0 && <section className="dnd-settings"><h3>Community alerts</h3><p>These settings control membership and channel changes in the selected community. Message and mention settings are managed separately for each conversation or channel below.</p><label className="field-label">Community<select value={selectedCommunity} onChange={(event) => { setSelectedCommunity(event.target.value); setCommunityPrefs(null) }}>{communities.map((community) => <option key={community.id} value={community.id}>{community.name}</option>)}</select></label>
      {communityPrefs && <><label className="notification-pref-check"><span>Member joins and leaves</span><input type="checkbox" checked={communityPrefs.member_events_enabled} onChange={(event) => setCommunityPrefs({ ...communityPrefs, member_events_enabled: event.target.checked })} /></label><label className="notification-pref-check"><span>Channel creation, updates and deletion</span><input type="checkbox" checked={communityPrefs.channel_events_enabled} onChange={(event) => setCommunityPrefs({ ...communityPrefs, channel_events_enabled: event.target.checked })} /></label><div className="dialog-actions"><button disabled={communitySaving} onClick={() => void saveCommunityPrefs()}>{communitySaving ? 'Saving…' : 'Save community alerts'}</button></div></>}
    </section>}
    {allTargets.length === 0 ? <p>No conversations or channels yet.</p> : <>
      <p>These settings apply only to the selected conversation or channel. They do not inherit the community-event settings above. New messages and mentions are enabled by default; muting suppresses both.</p>
      <label className="field-label">Conversation or channel<select value={selected} onChange={(event) => { setSelected(event.target.value); setValue(null); setSavedNotice('') }}>{allTargets.map((target) => <option key={target.id} value={target.id}>{target.label}</option>)}</select></label>
      {value && <div className="notification-preference-options">
        <label><span>New messages</span><input type="checkbox" checked={value.messages_enabled} onChange={(event) => setValue({ ...value, messages_enabled: event.target.checked })} /></label>
        <label><span>Mentions</span><input type="checkbox" checked={value.mentions_enabled} onChange={(event) => setValue({ ...value, mentions_enabled: event.target.checked })} /></label>
        <label className="field-label">Mute<select value={muteChoice} onChange={(event) => setMuteChoice(event.target.value)}><option value="off">Off</option><option value="timed">For 8 hours</option><option value="forever">Until I turn it back on</option></select></label>
      </div>}
      <div className="dialog-actions"><button disabled={!value || saving} onClick={() => void save()}>{saving ? 'Saving…' : 'Save settings'}</button></div>
      {savedNotice && <p className="notice success" role="status">{savedNotice}</p>}
    </>}
  </div>
}

function decodeVapidKey(key: string): ArrayBuffer {
  const padded = key.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - key.length % 4) % 4)
  const raw = atob(padded)
  return Uint8Array.from(raw, (char) => char.charCodeAt(0)).buffer as ArrayBuffer
}
