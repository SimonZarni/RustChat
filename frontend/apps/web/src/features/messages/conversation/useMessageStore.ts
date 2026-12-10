import { useCallback, useRef, useState } from 'react'
import { api } from '../../../lib/api'
import { mergeBySequence } from '../../../lib/format'
import type { Message } from '../../../types'
import type { ActiveIdRef } from './types'

/** The loaded messages, and the bounds of the page when viewing older history. */
export function useMessageStore(activeIdRef: ActiveIdRef) {
  const [messages, setMessages] = useState<Message[]>([])
  // Set while viewing history, so newer messages are not shown as if they followed on.
  const historyWindowRef = useRef<{ conversationId: string; upper: number } | null>(null)

  const mergeMessages = useCallback((incoming: Message[]) => {
    if (!incoming.length) return
    setMessages((current) => {
      const window = historyWindowRef.current
      if (!window) return mergeBySequence(current, incoming)
      const existing = new Set(current.map((message) => message.id))
      return mergeBySequence(current, incoming.filter((message) => message.conversation_id === window.conversationId && (message.sequence <= window.upper || existing.has(message.id))))
    })
  }, [])

  const refreshAttachments = useCallback(async (messageId: string) => {
    const conversationId = activeIdRef.current
    if (!conversationId) return
    try {
      const result = await api<{ attachments: NonNullable<Message['attachments']> }>(`/api/v1/conversations/${conversationId}/messages/${messageId}/attachments`)
      if (activeIdRef.current === conversationId) setMessages((current) => current.map((message) => message.id === messageId ? { ...message, attachments: result.attachments } : message))
    } catch { /* Reconnect history fetches attachment metadata again. */ }
  }, [activeIdRef])

  return { messages, setMessages, historyWindowRef, mergeMessages, refreshAttachments }
}
