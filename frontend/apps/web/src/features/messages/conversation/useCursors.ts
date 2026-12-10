import { useCallback, useRef, useState, type MutableRefObject } from 'react'
import { api, errorMessage } from '../../../lib/api'
import type { Message, ReadCursor } from '../../../types'
import type { ActiveIdRef } from './types'

export const toCursorMap = (cursors: ReadCursor[]) => Object.fromEntries(cursors.map((cursor) => [cursor.user_id, cursor.sequence]))

type Params = {
  activeIdRef: ActiveIdRef
  socketRef: MutableRefObject<WebSocket | null>
  onError: (message: string) => void
  onNotificationsRead: () => void
}

/** How far everyone has received and read the open conversation. */
export function useCursors({ activeIdRef, socketRef, onError, onNotificationsRead }: Params) {
  const [readCursors, setReadCursors] = useState<Record<string, number>>({})
  // Everyone's read positions as they were when the conversation opened, before this device moved its own: where "new messages" begin.
  const [openedReadState, setOpenedReadState] = useState<{ conversationId: string; cursors: Record<string, number> } | null>(null)
  const [deliveryCursors, setDeliveryCursors] = useState<Record<string, number>>({})

  // While a conversation is marked unread from a message it stays that way: opening it again, not new messages arriving, reads it.
  const markedUnreadIn = useRef<string | null>(null)

  const markRead = useCallback(async (sequence: number) => {
    const conversationId = activeIdRef.current
    if (!conversationId || sequence <= 0 || markedUnreadIn.current === conversationId) return
    try {
      const result = await api<{ cursor: ReadCursor }>(`/api/v1/conversations/${conversationId}/read-cursor`, { method: 'PUT', body: JSON.stringify({ sequence }) })
      const { user_id: who, sequence: position } = result.cursor
      if (activeIdRef.current === conversationId) setReadCursors((current) => ({ ...current, [who]: position }))
      onNotificationsRead()
    } catch { /* A later message or reconnect retries cursor synchronization. */ }
  }, [onNotificationsRead, activeIdRef])

  /** Moves your read position to just before `message`, so it and everything after count as unread. Resolves true on success. */
  const markUnreadFrom = useCallback(async (message: Message): Promise<boolean> => {
    const conversationId = activeIdRef.current
    if (!conversationId) return false
    try {
      const result = await api<{ cursor: ReadCursor }>(`/api/v1/conversations/${conversationId}/read-cursor/rewind`, { method: 'POST', body: JSON.stringify({ sequence: Math.max(0, message.sequence - 1) }) })
      markedUnreadIn.current = conversationId
      setReadCursors((current) => ({ ...current, [result.cursor.user_id]: result.cursor.sequence }))
      onNotificationsRead()
      return true
    } catch (cause) {
      onError(errorMessage(cause, 'Could not mark as unread'))
      return false
    }
  }, [onNotificationsRead, onError, activeIdRef])

  const recordDelivered = useCallback((sequence: number) => {
    const conversationId = activeIdRef.current
    if (!conversationId || sequence <= 0) return
    const socket = socketRef.current
    if (socket?.readyState === WebSocket.OPEN) {
      socket.send(JSON.stringify({ type: 'ack', conversation_id: conversationId, sequence }))
      return
    }
    void api<{ cursor: ReadCursor }>(`/api/v1/conversations/${conversationId}/delivery-cursor`, {
      method: 'PUT',
      body: JSON.stringify({ sequence }),
    }).then(({ cursor }) => {
      const { user_id: who, sequence: position } = cursor
      setDeliveryCursors((current) => ({ ...current, [who]: position }))
    }).catch(() => {})
  }, [socketRef, activeIdRef])

  const applyReadCursor = useCallback((userId: string, sequence: number) => setReadCursors((current) => ({ ...current, [userId]: sequence })), [])
  const applyDeliveryCursor = useCallback((userId: string, sequence: number) => setDeliveryCursors((current) => ({ ...current, [userId]: sequence })), [])
  const resetCursors = useCallback(() => {
    setOpenedReadState(null)
    setReadCursors({})
    setDeliveryCursors({})
  }, [])

  return {
    readCursors, setReadCursors, openedReadState, setOpenedReadState, deliveryCursors, setDeliveryCursors,
    markedUnreadIn, markRead, markUnreadFrom, recordDelivered, applyReadCursor, applyDeliveryCursor, resetCursors,
  }
}
