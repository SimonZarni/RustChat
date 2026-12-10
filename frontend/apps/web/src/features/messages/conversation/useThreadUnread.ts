import { useCallback, useRef, useState, type Dispatch, type SetStateAction } from 'react'
import { api } from '../../../lib/api'
import type { Message } from '../../../types'
import type { ActiveIdRef } from './types'

/** Unread replies per thread root. */
export function useThreadUnread(activeIdRef: ActiveIdRef, setMessages: Dispatch<SetStateAction<Message[]>>) {
  const [threadUnread, setThreadUnread] = useState<Record<string, number>>({})
  const viewedThread = useRef<string | null>(null)

  const refreshThreadRoot = useCallback(async (rootId: string) => {
    const conversationId = activeIdRef.current
    if (!conversationId) return
    try {
      const result = await api<{ root: Message; unread_count?: number }>(`/api/v1/conversations/${conversationId}/messages/${rootId}/thread?limit=1`)
      if (activeIdRef.current !== conversationId) return
      setMessages((current) => current.map((message) => message.id === rootId ? result.root : message))
      // A thread that is open is being read, so it never shows as unread.
      if (viewedThread.current !== rootId) setThreadUnread((current) => ({ ...current, [rootId]: result.unread_count ?? 0 }))
    } catch { /* A later sync or channel change resolves a stale hint. */ }
  }, [activeIdRef, setMessages])

  /** Marks the thread open in the side panel, so live updates do not flag it unread. */
  const setViewedThread = useCallback((rootId: string | null) => { viewedThread.current = rootId }, [])
  const clearThreadUnread = useCallback((rootId: string) => {
    setThreadUnread((current) => rootId in current ? Object.fromEntries(Object.entries(current).filter(([id]) => id !== rootId)) : current)
  }, [])

  return { threadUnread, setThreadUnread, refreshThreadRoot, setViewedThread, clearThreadUnread }
}
