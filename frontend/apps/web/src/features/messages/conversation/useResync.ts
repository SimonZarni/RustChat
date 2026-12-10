import { useCallback, type Dispatch, type SetStateAction } from 'react'
import { api } from '../../../lib/api'
import type { Message, MessageReaction, ReadCursor } from '../../../types'
import type { ActiveIdRef, ReplaceReactions } from './types'
import { toCursorMap } from './useCursors'

type Params = {
  activeIdRef: ActiveIdRef
  mergeMessages: (incoming: Message[]) => void
  replaceReactionsForMessages: ReplaceReactions
  recordDelivered: (sequence: number) => void
  setThreadUnread: Dispatch<SetStateAction<Record<string, number>>>
  setReadCursors: Dispatch<SetStateAction<Record<string, number>>>
  setDeliveryCursors: Dispatch<SetStateAction<Record<string, number>>>
}

export function useResync({ activeIdRef, mergeMessages, replaceReactionsForMessages, recordDelivered, setThreadUnread, setReadCursors, setDeliveryCursors }: Params) {
  /** Reloads recent messages, reactions and cursors after the socket (re)connects. */
  const resync = useCallback(async () => {
    const conversationId = activeIdRef.current
    if (!conversationId) return
    try {
      const synced = await api<{ messages: Message[]; thread_unread?: Record<string, number> }>(`/api/v1/conversations/${conversationId}/messages?limit=100`)
      if (activeIdRef.current === conversationId) { mergeMessages(synced.messages); setThreadUnread((current) => ({ ...current, ...synced.thread_unread })) }
      const messageIds = synced.messages.map((message) => message.id)
      if (messageIds.length) {
        const reactionPage = await api<{ reactions: MessageReaction[] }>(`/api/v1/conversations/${conversationId}/reactions?message_ids=${messageIds.join(',')}`)
        if (activeIdRef.current === conversationId) replaceReactionsForMessages(messageIds, reactionPage.reactions)
      }
      const [readPage, deliveryPage] = await Promise.all([
        api<{ cursors: ReadCursor[] }>(`/api/v1/conversations/${conversationId}/read-cursors`),
        api<{ cursors: ReadCursor[] }>(`/api/v1/conversations/${conversationId}/delivery-cursors`),
      ])
      if (activeIdRef.current === conversationId) {
        setReadCursors(toCursorMap(readPage.cursors))
        setDeliveryCursors(toCursorMap(deliveryPage.cursors))
      }
      const latestSequence = synced.messages.reduce((latest, message) => Math.max(latest, message.sequence), 0)
      if (latestSequence > 0) recordDelivered(latestSequence)
    } catch { /* A later reconnect can recover this page. */ }
  }, [mergeMessages, replaceReactionsForMessages, recordDelivered, activeIdRef, setThreadUnread, setReadCursors, setDeliveryCursors])

  return resync
}
