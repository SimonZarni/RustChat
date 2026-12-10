import { useEffect, useRef, useState } from 'react'
import type { Message } from '../../types'
import type { useConversation } from '../messages/useConversation'
import type { SearchHit } from '../search/useMessageSearch'
import type { OpenNotified } from './useOpenNotified'

const HIGHLIGHT_MS = 3000

export type OpenThread = { conversation: string; root: string; jump?: { id: string; sequence: number } }

/** Takes the reader to one message from search or pins, and highlights it briefly. */
export function useMessageJump(activeId: string | null, conversation: ReturnType<typeof useConversation>, openNotified: OpenNotified) {
  // Wait for the selected conversation to finish loading before opening the result.
  const [pendingJump, setPendingJump] = useState<{ conversationId: string; messageId: string; sequence: number } | null>(null)
  const jumpRequest = useRef(0)
  const [highlightId, setHighlightId] = useState<string | null>(null)
  const [openThread, setOpenThread] = useState<OpenThread | null>(null)

  function startJump() {
    const request = ++jumpRequest.current
    setHighlightId(null)
    setPendingJump(null)
    return request
  }

  function openSearchHit(hit: SearchHit) {
    const request = startJump()
    void openNotified(hit.conversation_id, hit.channel?.community_id ?? null).then((opened) => {
      if (!opened || request !== jumpRequest.current) return
      if (hit.thread_root_id) setOpenThread({ conversation: hit.conversation_id, root: hit.thread_root_id, jump: { id: hit.message_id, sequence: hit.sequence } })
      else { setOpenThread(null); setPendingJump({ conversationId: hit.conversation_id, messageId: hit.message_id, sequence: hit.sequence }) }
    })
  }

  function openPinned(message: Pick<Message, 'id' | 'conversation_id' | 'sequence' | 'thread_root_id'>) {
    startJump()
    if (message.thread_root_id) {
      setOpenThread({ conversation: message.conversation_id, root: message.thread_root_id, jump: { id: message.id, sequence: message.sequence } })
      return
    }
    setOpenThread(null)
    void conversation.jumpToMessage(message).then((found) => { if (found) setHighlightId(message.id) })
  }

  const { jumpToMessage, activeIdRef, loading } = conversation
  // Fetch the bounded page containing the result directly, regardless of its age.
  useEffect(() => {
    if (!pendingJump || activeId !== pendingJump.conversationId || loading) return
    const request = jumpRequest.current
    setPendingJump(null)
    void jumpToMessage({ id: pendingJump.messageId, conversation_id: pendingJump.conversationId, sequence: pendingJump.sequence }).then((found) => {
      if (found && request === jumpRequest.current && activeIdRef.current === pendingJump.conversationId) setHighlightId(pendingJump.messageId)
    })
  }, [pendingJump, activeId, loading, jumpToMessage, activeIdRef])
  useEffect(() => {
    if (!highlightId) return
    const timer = window.setTimeout(() => setHighlightId(null), HIGHLIGHT_MS)
    return () => window.clearTimeout(timer)
  }, [highlightId])

  return { highlightId, openThread, setOpenThread, openSearchHit, openPinned }
}

export type MessageJump = ReturnType<typeof useMessageJump>
