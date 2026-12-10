import { useCallback, useRef, useState, type MutableRefObject } from 'react'
import { useDialogs } from '../../../components/dialogs-context'
import { api, errorMessage } from '../../../lib/api'
import { uuid7 } from '../../../lib/ids'
import type { Message } from '../../../types'
import type { ActiveIdRef } from './types'

type Params = {
  activeId: string | null
  activeIdRef: ActiveIdRef
  historyWindowRef: MutableRefObject<{ conversationId: string; upper: number } | null>
  mergeMessages: (incoming: Message[]) => void
  markRead: (sequence: number) => Promise<void>
  jumpToLatest: () => Promise<boolean>
  onError: (message: string) => void
}

/** Sending, replying, editing and deleting. */
export function useMessageWrites({ activeId, activeIdRef, historyWindowRef, mergeMessages, markRead, jumpToLatest, onError }: Params) {
  const dialogs = useDialogs()
  const [reply, setReplyTo] = useState<Message | null>(null)
  // A reply belongs to the conversation it was started in.
  const replyTo = reply?.conversation_id === activeId ? reply : null
  const pendingSend = useRef<{ key: string; id: string } | null>(null)

  /** Sends a message; throws (after reporting the error) so the composer can restore its draft. */
  const send = useCallback(async (content: string, attachmentIds: string[] = [], draftClear?: { userId: string; revision?: number; content?: string; replyToId?: string | null }, clientMessageId?: string) => {
    if (!activeId) return
    onError('')
    const replyId = draftClear && 'replyToId' in draftClear ? draftClear.replyToId ?? null : replyTo?.id ?? null
    const key = JSON.stringify([activeId, content, attachmentIds, replyId])
    if (pendingSend.current?.key !== key || (clientMessageId && pendingSend.current.id !== clientMessageId)) pendingSend.current = { key, id: clientMessageId ?? uuid7() }
    const attempt = pendingSend.current
    try {
      const result = await api<{ message: Message }>(`/api/v1/conversations/${activeId}/messages`, {
        method: 'POST',
        body: JSON.stringify({ client_message_id: attempt.id, reply_to_message_id: replyId, content, attachment_ids: attachmentIds, ...(draftClear ? { expected_user_id: draftClear.userId, draft_revision: draftClear.revision, draft_content: draftClear.content } : {}) }),
      })
      if (pendingSend.current === attempt) pendingSend.current = null
      if (activeIdRef.current !== activeId) return
      setReplyTo((current) => current?.id === replyId ? null : current)
      if (!result.message.thread_root_id || result.message.also_in_channel) mergeMessages([result.message])
      if (historyWindowRef.current?.conversationId === activeId) void jumpToLatest()
      void markRead(result.message.sequence)
    } catch (cause) {
      if (activeIdRef.current === activeId) onError(errorMessage(cause, 'Message could not be sent'))
      throw cause
    }
  }, [activeId, replyTo, mergeMessages, markRead, onError, jumpToLatest, activeIdRef, historyWindowRef])

  const edit = useCallback(async (message: Message) => {
    const updated = await dialogs.prompt({ title: 'Edit message', label: 'Message', initialValue: message.content, multiline: true, maxLength: 4000, confirmLabel: 'Save' })
    if (updated === null || !updated.trim()) return
    try {
      const result = await api<{ message: Message }>(`/api/v1/conversations/${activeId}/messages/${message.id}`, { method: 'PATCH', body: JSON.stringify({ content: updated.trim() }) })
      if (!result.message.thread_root_id || result.message.also_in_channel) mergeMessages([result.message])
    } catch (cause) { onError(errorMessage(cause, 'Could not edit message')) }
  }, [activeId, dialogs, mergeMessages, onError])

  const remove = useCallback(async (message: Message) => {
    if (!await dialogs.confirm({ title: 'Delete this message?', detail: 'This removes its text for everyone in the conversation.', confirmLabel: 'Delete', danger: true })) return
    try {
      const result = await api<{ message: Message }>(`/api/v1/conversations/${activeId}/messages/${message.id}`, { method: 'DELETE' })
      if (!result.message.thread_root_id || result.message.also_in_channel) mergeMessages([result.message])
    } catch (cause) { onError(errorMessage(cause, 'Could not delete message')) }
  }, [activeId, dialogs, mergeMessages, onError])

  const resetWrites = useCallback(() => {
    setReplyTo(null)
    pendingSend.current = null
  }, [])

  return { replyTo, setReplyTo, send, edit, remove, resetWrites }
}
