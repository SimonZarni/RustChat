import { useCallback, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from 'react'
import { api, errorMessage } from '../../../lib/api'
import { mergeBySequence } from '../../../lib/format'
import type { Message, MessageReaction } from '../../../types'
import type { ActiveIdRef, MessagePage, ReplaceReactions } from './types'

type Params = {
  activeId: string | null
  activeIdRef: ActiveIdRef
  historyWindowRef: MutableRefObject<{ conversationId: string; upper: number } | null>
  setMessages: Dispatch<SetStateAction<Message[]>>
  setThreadUnread: Dispatch<SetStateAction<Record<string, number>>>
  replaceReactionsForMessages: ReplaceReactions
  resync: () => Promise<void>
  recordDelivered: (sequence: number) => void
  markRead: (sequence: number) => Promise<void>
  onError: (message: string) => void
}

/** Paging back through older messages, and jumping to one of them and back. */
export function useHistory({ activeId, activeIdRef, historyWindowRef, setMessages, setThreadUnread, replaceReactionsForMessages, resync, recordDelivered, markRead, onError }: Params) {
  const [older, setOlder] = useState<{ conversationId: string | null; cursor: number | null }>({ conversationId: null, cursor: null })
  const [loadingOlder, setLoadingOlder] = useState(false)
  // Belongs to the conversation it was set in; derive instead of resetting in an effect.
  const olderCursor = older.conversationId === activeId ? older.cursor : null
  const historyRequest = useRef(0)
  const historySession = useMemo(() => ({ conversationId: activeId }), [activeId])
  const [historicalSession, setHistoricalSession] = useState<object | null>(null)
  const [loadingSession, setLoadingSession] = useState<object | null>(null)
  useLayoutEffect(() => {
    historyWindowRef.current = null
    historyRequest.current++
  }, [activeId, historyWindowRef])

  /** Resolves true when an older page was loaded. */
  const loadOlder = useCallback(async (): Promise<boolean> => {
    if (!activeId || olderCursor === null || loadingOlder) return false
    setLoadingOlder(true)
    const request = historyRequest.current
    try {
      const page = await api<MessagePage>(`/api/v1/conversations/${activeId}/messages?before_sequence=${olderCursor}&limit=50`)
      if (request !== historyRequest.current || activeIdRef.current !== activeId) return false
      setMessages((current) => mergeBySequence(current, page.messages))
      setThreadUnread((current) => ({ ...current, ...page.thread_unread }))
      setOlder({ conversationId: activeId, cursor: page.next_before })
      return true
    } catch (cause) {
      onError(errorMessage(cause, 'Could not load older messages'))
      return false
    } finally { setLoadingOlder(false) }
  }, [activeId, olderCursor, loadingOlder, onError, activeIdRef, setMessages, setThreadUnread])

  /** Load one bounded historical page, without presenting it as adjacent to recent history. */
  const jumpToMessage = useCallback(async (message: Pick<Message, 'id' | 'conversation_id' | 'sequence'>): Promise<boolean> => {
    const id = activeIdRef.current
    if (!id || message.conversation_id !== id) return false
    const request = ++historyRequest.current
    setLoadingSession(historySession)
    try {
      const page = await api<MessagePage>(`/api/v1/conversations/${id}/messages?before_sequence=${message.sequence + 1}&limit=50`)
      if (request !== historyRequest.current || activeIdRef.current !== id) return false
      if (!page.messages.some((item) => item.id === message.id && !item.deleted_at)) {
        onError('Could not find that message. It may have been deleted or is no longer available.')
        return false
      }
      historyWindowRef.current = { conversationId: id, upper: message.sequence }
      setHistoricalSession(historySession)
      setMessages([...page.messages].reverse())
      setOlder({ conversationId: id, cursor: page.next_before })
      setThreadUnread((current) => ({ ...current, ...page.thread_unread }))
      const ids = page.messages.map((item) => item.id)
      if (ids.length) void api<{ reactions: MessageReaction[] }>(`/api/v1/conversations/${id}/reactions?message_ids=${ids.join(',')}`).then((result) => {
        if (request === historyRequest.current && activeIdRef.current === id) replaceReactionsForMessages(ids, result.reactions)
      }).catch(() => {})
      return true
    } catch (cause) {
      if (request === historyRequest.current && activeIdRef.current === id) onError(errorMessage(cause, 'Could not open the message'))
      return false
    } finally { if (request === historyRequest.current) setLoadingSession(null) }
  }, [onError, replaceReactionsForMessages, historySession, activeIdRef, historyWindowRef, setMessages, setThreadUnread])

  const jumpToLatest = useCallback(async (): Promise<boolean> => {
    const id = activeIdRef.current
    if (!id) return false
    const request = ++historyRequest.current
    setLoadingSession(historySession)
    try {
      const page = await api<MessagePage>(`/api/v1/conversations/${id}/messages?limit=50`)
      if (request !== historyRequest.current || activeIdRef.current !== id) return false
      historyWindowRef.current = null
      setHistoricalSession(null)
      setMessages([...page.messages].reverse())
      setOlder({ conversationId: id, cursor: page.next_before })
      setThreadUnread((current) => ({ ...current, ...page.thread_unread }))
      void resync()
      const latest = page.messages.reduce((sequence, message) => Math.max(sequence, message.sequence), 0)
      if (latest > 0) { recordDelivered(latest); void markRead(latest) }
      const ids = page.messages.map((item) => item.id)
      if (ids.length) void api<{ reactions: MessageReaction[] }>(`/api/v1/conversations/${id}/reactions?message_ids=${ids.join(',')}`).then((result) => {
        if (request === historyRequest.current && activeIdRef.current === id) replaceReactionsForMessages(ids, result.reactions)
      }).catch(() => {})
      return true
    } catch (cause) {
      if (request === historyRequest.current && activeIdRef.current === id) onError(errorMessage(cause, 'Could not load recent messages'))
      return false
    } finally { if (request === historyRequest.current) setLoadingSession(null) }
  }, [onError, replaceReactionsForMessages, resync, historySession, recordDelivered, markRead, activeIdRef, historyWindowRef, setMessages, setThreadUnread])

  const resetHistory = useCallback(() => {
    setOlder({ conversationId: null, cursor: null })
    historyWindowRef.current = null
    historyRequest.current++
    setHistoricalSession(null)
    setLoadingSession(null)
  }, [historyWindowRef])

  return {
    setOlder, olderCursor, loadingOlder, loadOlder, jumpToMessage, jumpToLatest, resetHistory,
    viewingHistory: historicalSession === historySession && activeId !== null,
    jumpLoading: loadingSession === historySession && activeId !== null,
  }
}
