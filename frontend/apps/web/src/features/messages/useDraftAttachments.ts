import { useEffect, useLayoutEffect, useRef, type Dispatch, type RefObject, type SetStateAction } from 'react'
import { api } from '../../lib/api'

export type Upload = { localId: string; attachmentId?: string; name: string; size: number; progress: number; status: 'uploading' | 'ready' | 'failed'; error?: string }
type Stored = { id: string; file_name: string; byte_size: number }

/**
 * Keeps the composer's finished files in step with the server, so files attached on
 * another device appear here and ones sent or removed there disappear. `dismissed`
 * holds files already sent or removed here, which a slower response must not bring back.
 */
export function useDraftAttachments(conversationId: string, threadRootId: string | undefined, uploads: Upload[], setUploads: Dispatch<SetStateAction<Upload[]>>, sending: RefObject<boolean>, dismissed: RefObject<Set<string>>) {
  const latest = useRef(uploads)
  useLayoutEffect(() => { latest.current = uploads })
  const refreshRef = useRef(() => {})

  useEffect(() => {
    let alive = true
    const path = `/api/v1/conversations/${conversationId}/draft/attachments${threadRootId ? `?thread_root_id=${encodeURIComponent(threadRootId)}` : ''}`
    async function refresh() {
      if (sending.current) return
      // Only files that were ready before this request can be judged missing from its answer.
      const before = new Set(latest.current.flatMap((item) => item.status === 'ready' && item.attachmentId ? [item.attachmentId] : []))
      try {
        const result = await api<{ attachments?: Stored[] }>(path)
        if (!alive || sending.current || !Array.isArray(result.attachments)) return
        const stored = result.attachments.filter((item) => !dismissed.current.has(item.id))
        const ids = new Set(stored.map((item) => item.id))
        setUploads((current) => {
          const kept = current.filter((item) => !(item.attachmentId && before.has(item.attachmentId) && !ids.has(item.attachmentId)))
          const known = new Set(kept.map((item) => item.attachmentId))
          const added = stored.filter((item) => !known.has(item.id)).map((item): Upload => ({ localId: item.id, attachmentId: item.id, name: item.file_name, size: item.byte_size, progress: 100, status: 'ready' }))
          return added.length || kept.length !== current.length ? [...kept, ...added] : current
        })
      } catch { /* Storage may be off or the network down; files chosen here still work. */ }
    }
    const run = () => { void refresh() }
    refreshRef.current = run
    run()
    const interval = window.setInterval(run, 15000)
    window.addEventListener('online', run)
    window.addEventListener('focus', run)
    return () => { alive = false; window.clearInterval(interval); window.removeEventListener('online', run); window.removeEventListener('focus', run) }
  }, [conversationId, threadRootId, setUploads, sending, dismissed])

  return refreshRef
}
