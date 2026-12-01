import { useCallback, useEffect, useRef, useState } from 'react'
import { Dialog } from '../../components/Dialog'
import { api, errorMessage } from '../../lib/api'

export type ThreadInboxItem = { root_id: string; conversation_id: string; community_id: string | null; conversation_name: string; preview: string; activity_at: string; unread_count: number }
type Page = { threads: ThreadInboxItem[]; next_cursor: string | null }

export function ThreadsInbox({ onClose, onOpen }: { onClose: () => void; onOpen: (item: ThreadInboxItem) => void }) {
  const [items, setItems] = useState<ThreadInboxItem[]>([])
  const [cursor, setCursor] = useState<string | null>(null)
  const [loading, setLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const [error, setError] = useState('')
  const generation = useRef(0)
  const loadedPages = useRef(1)
  const refreshing = useRef(false)
  const loadingMoreRef = useRef(false)
  const refresh = useCallback(async () => {
    const request = ++generation.current
    refreshing.current = true
    try {
      const refreshed: ThreadInboxItem[] = []
      let next: string | null = null
      for (let index = 0; index < loadedPages.current; index++) {
        const page: Page = await api<Page>(`/api/v1/threads?limit=20${next ? `&before=${encodeURIComponent(next)}` : ''}`)
        if (request !== generation.current) return
        refreshed.push(...page.threads.filter((item) => !refreshed.some((known) => known.root_id === item.root_id)))
        next = page.next_cursor
        if (!next) break
      }
      setItems(refreshed); setCursor(next); setError('')
    } catch (cause) { if (request === generation.current) setError(errorMessage(cause, 'Could not load threads')) }
    finally { if (request === generation.current) { refreshing.current = false; setLoading(false); setLoadingMore(false) } }
  }, [])
  useEffect(() => {
    const activeGeneration = generation
    void Promise.resolve().then(refresh)
    const onUpdate = () => { void refresh() }
    window.addEventListener('rustchat:thread-inbox-updated', onUpdate)
    window.addEventListener('rustchat:thread-updated', onUpdate)
    window.addEventListener('rustchat:thread-reconnected', onUpdate)
    window.addEventListener('focus', onUpdate)
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible' && !refreshing.current && !loadingMoreRef.current) onUpdate() }, 5000)
    return () => { activeGeneration.current++; window.clearInterval(timer); window.removeEventListener('rustchat:thread-inbox-updated', onUpdate); window.removeEventListener('rustchat:thread-updated', onUpdate); window.removeEventListener('rustchat:thread-reconnected', onUpdate); window.removeEventListener('focus', onUpdate) }
  }, [refresh])
  async function more() {
    if (!cursor || loadingMore || loadingMoreRef.current) return
    setLoadingMore(true)
    loadingMoreRef.current = true
    const request = generation.current
    try {
      const page = await api<Page>(`/api/v1/threads?limit=20&before=${encodeURIComponent(cursor)}`)
      if (request !== generation.current) return
      setItems((current) => [...current, ...page.threads.filter((item) => !current.some((known) => known.root_id === item.root_id))])
      loadedPages.current += 1
      setCursor(page.next_cursor); setError('')
    } catch (cause) { if (request === generation.current) setError(errorMessage(cause, 'Could not load more threads')) }
    finally { loadingMoreRef.current = false; if (request === generation.current) setLoadingMore(false) }
  }
  return <Dialog titleId="threads-title" closeLabel="Close threads" onClose={onClose} closeOnBackdrop className="threads-inbox">
    <p className="eyebrow">YOUR CONVERSATIONS</p><h2 id="threads-title">Threads</h2>
    {loading && <p role="status">Loading threads...</p>}
    {error && <p role="alert">{error} <button type="button" onClick={() => void refresh()}>Retry</button></p>}
    {!loading && !error && items.length === 0 && <p>No followed threads yet.</p>}
    {items.length > 0 && <ul className="threads-inbox-list" aria-label="Followed threads">{items.map((item) => <li key={item.root_id}><button type="button" onClick={() => onOpen(item)}><strong>{item.conversation_name}</strong><span>{item.preview}</span><small><time dateTime={item.activity_at}>{new Date(item.activity_at).toLocaleString()}</time>{item.unread_count > 0 && <b> - {item.unread_count} unread {item.unread_count === 1 ? 'reply' : 'replies'}</b>}</small></button></li>)}</ul>}
    {cursor && <button type="button" className="outline-button" onClick={() => void more()} disabled={loadingMore}>{loadingMore ? 'Loading...' : 'Load more threads'}</button>}
  </Dialog>
}
