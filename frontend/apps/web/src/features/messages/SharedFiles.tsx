import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { Message, MessageAttachment } from '../../types'

type Item = MessageAttachment & { message_id: string; message_sequence: number; thread_root_id: string | null }
type Page = { files: Item[]; next_before_sequence: number | null; next_before_id: string | null; used_bytes: number; quota_bytes: number | null }
type Cursor = { sequence: number; id: string }
type Target = Pick<Message, 'id' | 'conversation_id' | 'sequence' | 'thread_root_id'>
const size = (bytes: number) => {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KiB`
  if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MiB`
  return `${(bytes / 1024 ** 3).toFixed(1)} GiB`
}

export function SharedFiles({ conversationId, onClose, onOpen }: { conversationId: string; onClose: () => void; onOpen: (message: Target) => void }) {
  const [category, setCategory] = useState('all')
  const [files, setFiles] = useState<Item[]>([])
  const [cursor, setCursor] = useState<Cursor | null>(null)
  const [usage, setUsage] = useState<{ used: number; quota: number | null } | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const heading = useRef<HTMLHeadingElement>(null)
  const panel = useRef<HTMLElement>(null)
  const opener = useRef(document.activeElement)
  const epoch = useRef(0)

  const load = useCallback(async (before?: Cursor) => {
    const request = ++epoch.current
    setLoading(true); setError('')
    try {
      const query = new URLSearchParams({ category, limit: '50' })
      if (before) { query.set('before_sequence', String(before.sequence)); query.set('before_id', before.id) }
      const result = await api<Page>(`/api/v1/conversations/${conversationId}/files?${query}`)
      if (epoch.current !== request) return
      setFiles((current) => before ? [...current, ...result.files.filter((item) => !current.some((old) => old.id === item.id))] : result.files)
      setCursor(result.next_before_sequence && result.next_before_id ? { sequence: result.next_before_sequence, id: result.next_before_id } : null)
      setUsage({ used: result.used_bytes, quota: result.quota_bytes })
    } catch (cause) { if (epoch.current === request) setError(errorMessage(cause, 'Could not load shared files')) }
    finally { if (epoch.current === request) setLoading(false) }
  }, [category, conversationId])

  useEffect(() => {
    const requests = epoch
    let active = true
    void Promise.resolve().then(() => { if (active) void load() })
    return () => { active = false; requests.current++ }
  }, [load])
  useEffect(() => {
    heading.current?.focus()
    const previous = opener.current
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape') { event.preventDefault(); onClose(); return }
      if (event.key !== 'Tab' || !panel.current) return
      const items = Array.from(panel.current.querySelectorAll<HTMLElement>('button:not([disabled]), select:not([disabled])'))
      const first = items[0], last = items.at(-1)
      if (!first || !last) { event.preventDefault(); return }
      if (event.shiftKey && (document.activeElement === first || document.activeElement === heading.current || !panel.current.contains(document.activeElement))) { event.preventDefault(); last.focus() }
      else if (!event.shiftKey && (document.activeElement === last || !panel.current.contains(document.activeElement))) { event.preventDefault(); first.focus() }
    }
    window.addEventListener('keydown', key)
    return () => { window.removeEventListener('keydown', key); if (previous instanceof HTMLElement && previous.isConnected) previous.focus() }
  }, [onClose])

  return <aside ref={panel} className="pinned-panel" role="dialog" aria-modal="true" aria-labelledby="shared-files-heading">
    <header className="thread-header"><h2 id="shared-files-heading" ref={heading} tabIndex={-1}>Shared files</h2><button type="button" onClick={onClose} aria-label="Close shared files">×</button></header>
    {usage && <p>Your storage: {size(usage.used)}{usage.quota === null ? ' (quota unavailable)' : ` of ${size(usage.quota)}`}</p>}
    <label className="shared-files-filter">File type <select value={category} onChange={(event) => { setFiles([]); setCursor(null); setCategory(event.target.value) }}><option value="all">All files</option><option value="image">Images</option><option value="pdf">PDFs</option><option value="text">Text files</option></select></label>
    {error && <p role="alert">{error} <button type="button" onClick={() => void load(cursor ?? undefined)}>Retry</button></p>}
    {loading && <p role="status">Loading files…</p>}
    {!loading && !error && files.length === 0 && <p>No shared files found.</p>}
    <ul className="pinned-list">{files.map((file) => <li key={file.id}><button type="button" onClick={() => onOpen({ id: file.message_id, conversation_id: conversationId, sequence: file.message_sequence, thread_root_id: file.thread_root_id })}><strong>{file.file_name}</strong><small>{file.media_type} · {size(file.byte_size)}</small><span>Open message{file.thread_root_id ? ' in thread' : ''}</span></button></li>)}</ul>
    {cursor && <button type="button" disabled={loading} onClick={() => void load(cursor)}>Load older files</button>}
  </aside>
}
