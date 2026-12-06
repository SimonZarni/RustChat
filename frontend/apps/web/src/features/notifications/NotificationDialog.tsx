import { useCallback, useEffect, useRef, useState } from 'react'
import { Dialog } from '../../components/Dialog'
import { api, errorMessage } from '../../lib/api'
import type { Notification } from './useNotifications'

type Cursor = { created_at: string; id: string }
type Page = { notifications: Notification[]; unread_count: number; next_cursor?: Cursor | null }

export function NotificationDialog({
  items, unreadCount, onClose, onRead, onReadAll, onRefresh, onOpenConversation, onOpenFriends, onOpenCommunity,
}: {
  items: Notification[]; unreadCount: number; onClose: () => void; onRead: (id: string) => Promise<void>
  onReadAll: () => Promise<void>; onRefresh: () => Promise<void>; onOpenConversation: (id: string, kind: Notification['kind'], communityId: string | null, threadRootId?: string | null) => void; onOpenFriends: () => void; onOpenCommunity: (id: string) => void
}) {
  const [read, setRead] = useState('all')
  const [kind, setKind] = useState('all')
  const [rows, setRows] = useState<Notification[]>(items)
  const [cursor, setCursor] = useState<Cursor | null>(null)
  const [selected, setSelected] = useState<string[]>([])
  const [loading, setLoading] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const request = useRef(0)
  const mounted = useRef(false)
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])
  const load = useCallback(async (before?: Cursor) => {
    const generation = ++request.current
    setLoading(true); setError('')
    try {
      const query = new URLSearchParams({ limit: '50' })
      if (read !== 'all') query.set('read', read)
      if (kind !== 'all') query.set('kind', kind)
      if (before) { query.set('before_created_at', before.created_at); query.set('before_id', before.id) }
      const page = await api<Page>(`/api/v1/notifications?${query}`)
      if (request.current !== generation) return
      const received = page.notifications ?? []
      setRows((current) => before ? [...current, ...received.filter((item) => !current.some((old) => old.id === item.id))] : received)
      setCursor(page.next_cursor ?? null)
    } catch (cause) { if (request.current === generation) setError(errorMessage(cause, 'Could not load notifications')) }
    finally { if (request.current === generation) setLoading(false) }
  }, [read, kind])
  useEffect(() => {
    if (selected.length) return
    let active = true
    const current = request
    void Promise.resolve().then(() => { if (active) void load() })
    return () => { active = false; current.current++ }
  }, [load, items, selected.length])
  async function markSelected() {
    if (!selected.length || saving) return
    setSaving(true); setError('')
    try {
      await api('/api/v1/notifications/read-selected', { method: 'PUT', body: JSON.stringify({ notification_ids: selected }) })
      if (!mounted.current) return
      setSelected([])
      let refreshFailed = false
      try { await onRefresh() } catch { refreshFailed = true }
      if (!mounted.current) return
      await load()
      if (refreshFailed && mounted.current) setError('Selected notifications were marked read, but the inbox count could not refresh.')
    } catch (cause) { if (mounted.current) setError(errorMessage(cause, 'Could not mark selected notifications read')) }
    finally { if (mounted.current) setSaving(false) }
  }
  return <Dialog className="notification-dialog" titleId="notifications-title" closeLabel="Close notifications" onClose={onClose} closeOnBackdrop>
    <p className="eyebrow">YOUR INBOX</p>
    <div className="notification-heading"><h2 id="notifications-title">Notifications</h2><button className="text-button" disabled={!unreadCount} onClick={() => void onReadAll().then(() => { setSelected([]); void load() })}>Mark all read</button></div>
    <div className="notification-filters"><label>Read status<select value={read} onChange={(event) => { setSelected([]); setRows([]); setCursor(null); setRead(event.target.value) }}><option value="all">All</option><option value="unread">Unread</option><option value="read">Read</option></select></label><label>Type<select value={kind} onChange={(event) => { setSelected([]); setRows([]); setCursor(null); setKind(event.target.value) }}><option value="all">All types</option><option value="direct_message">Messages</option><option value="mention">Mentions</option><option value="thread_reply">Thread replies</option><option value="missed_call">Missed calls</option><option value="friend_request">Friend requests</option><option value="community_event">Community events</option></select></label></div>
    <button type="button" disabled={!selected.length || saving} onClick={() => void markSelected()}>{saving ? 'Marking…' : `Mark selected read${selected.length ? ` (${selected.length})` : ''}`}</button>
    {selected.length >= 100 && <p role="status">You can select up to 100 notifications at a time.</p>}
    {error && <p role="alert">{error} <button type="button" onClick={() => void load(cursor ?? undefined)}>Retry</button></p>}
    {loading && <p role="status">Loading notifications…</p>}
    {!loading && !error && rows.length === 0 ? <p className="notification-empty">No notifications match these filters.</p> : <div className="notification-list">
      {rows.map((item) => {
        const actor = item.actor_username ? `@${item.actor_username}` : item.actor_webhook_name ? `${item.actor_webhook_name} (webhook)` : 'Someone'
        const description = item.kind === 'missed_call' ? 'called you — missed call' : item.kind === 'direct_message' ? 'sent you a message' : item.kind === 'mention' ? 'mentioned you' : item.kind === 'thread_reply' ? 'replied in a thread you follow' : item.kind === 'friend_request' ? 'sent you a friend request' : item.event_type === 'member_joined' ? 'joined your community' : item.event_type === 'member_left' ? 'left your community' : item.event_type === 'member_removed' ? 'removed a community member' : item.event_type === 'channel_created' ? 'created a channel' : item.event_type === 'channel_updated' ? 'updated a channel' : 'deleted a channel'
        return <div className="notification-entry-row" key={item.id}><input type="checkbox" aria-label={`Select notification from ${actor}: ${description}, ${new Date(item.created_at).toLocaleString()}`} checked={selected.includes(item.id)} disabled={!selected.includes(item.id) && selected.length >= 100} onChange={(event) => { const checked = event.target.checked; if (checked && loading) { request.current++; setLoading(false) } setSelected((current) => checked ? [...current, item.id] : current.filter((id) => id !== item.id)) }} /><button className={`notification-row ${item.read_at ? '' : 'unread'}`} onClick={() => {
          void onRead(item.id)
          if (item.conversation_id) { onClose(); onOpenConversation(item.conversation_id, item.kind, item.community_id, item.thread_root_id) }
          else if (item.community_id) { onClose(); onOpenCommunity(item.community_id) }
          else { onClose(); onOpenFriends() }
        }}><span className="notification-dot" aria-hidden="true" /><span className="notification-copy"><strong>{actor}</strong> {description}<time>{new Date(item.created_at).toLocaleString()}</time></span></button></div>
      })}
    </div>}
    {cursor && <button type="button" disabled={loading} onClick={() => void load(cursor)}>Load earlier notifications</button>}
  </Dialog>
}
