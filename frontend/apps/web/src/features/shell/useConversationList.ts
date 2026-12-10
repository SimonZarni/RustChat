import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { Conversation } from '../../types'

/** Quiet period that merges bursts of reads and messages into one list refresh. */
const CONVERSATION_REFRESH_DELAY_MS = 800
/** Fallback for activity that has no realtime signal, such as group messages in conversations that are not open. */
const CONVERSATION_POLL_MS = 30_000

/** The conversation list and which conversation is selected. */
export function useConversationList(userId: string | undefined) {
  const [conversations, setConversations] = useState<Conversation[]>([])
  const [activeId, setActiveId] = useState<string | null>(null)
  const [mobileList, setMobileList] = useState(true)
  // Counters that let a newer request or navigation discard an older one's result.
  const conversationRequestRef = useRef(0)
  const navigationRequestRef = useRef(0)
  const receivedActivityRef = useRef(false)
  const refreshTimerRef = useRef(0)

  const refreshConversations = useCallback(async (selectFirst = false) => {
    if (!userId) return
    const request = ++conversationRequestRef.current
    const result = await api<{ conversations: Conversation[] }>('/api/v1/conversations?limit=100')
    if (request !== conversationRequestRef.current) return
    setConversations(result.conversations)
    if (selectFirst && !receivedActivityRef.current) setActiveId((current) => current ?? result.conversations[0]?.id ?? null)
  }, [userId])
  // Previews, ordering and unread counts come from the server. Reads, sends and
  // incoming activity ask for a refresh, coalesced so a burst makes one request.
  const scheduleConversationRefresh = useCallback(() => {
    if (refreshTimerRef.current) return
    refreshTimerRef.current = window.setTimeout(() => {
      refreshTimerRef.current = 0
      void refreshConversations().catch(() => {})
    }, CONVERSATION_REFRESH_DELAY_MS)
  }, [refreshConversations])

  const openConversation = useCallback((conversationId: string) => {
    navigationRequestRef.current += 1
    setActiveId(conversationId)
    setMobileList(false)
  }, [])
  /** Leaves the open conversation and shows the list. */
  const showList = useCallback(() => {
    navigationRequestRef.current += 1
    setActiveId(null)
    setMobileList(true)
  }, [])
  /** Deselects without leaving the current view, e.g. when switching community. */
  const clearActive = useCallback(() => {
    navigationRequestRef.current += 1
    setActiveId(null)
  }, [])
  const reset = useCallback(() => {
    conversationRequestRef.current += 1
    navigationRequestRef.current += 1
    receivedActivityRef.current = false
    setConversations([])
    setActiveId(null)
  }, [])

  return {
    conversations, setConversations, activeId, setActiveId, mobileList, setMobileList,
    conversationRequestRef, navigationRequestRef, receivedActivityRef, refreshTimerRef,
    refreshConversations, scheduleConversationRefresh, openConversation, showList, clearActive, reset,
  }
}

export type ConversationListState = ReturnType<typeof useConversationList>

/** Loads the list on sign-in and keeps it current on focus and on a slow poll. */
export function useConversationPolling(list: ConversationListState, userId: string | undefined, onError: (message: string) => void) {
  const { refreshConversations, conversationRequestRef, refreshTimerRef } = list
  useEffect(() => {
    if (!userId) return
    void refreshConversations(true).catch((cause: unknown) => onError(errorMessage(cause, 'Could not load conversations')))
    const onFocus = () => { void refreshConversations().catch(() => {}) }
    window.addEventListener('focus', onFocus)
    const poll = window.setInterval(() => { if (document.visibilityState === 'visible') void refreshConversations().catch(() => {}) }, CONVERSATION_POLL_MS)
    return () => {
      conversationRequestRef.current += 1
      window.removeEventListener('focus', onFocus)
      window.clearInterval(poll)
      window.clearTimeout(refreshTimerRef.current)
      refreshTimerRef.current = 0
    }
  }, [userId, refreshConversations, onError, conversationRequestRef, refreshTimerRef])
}
