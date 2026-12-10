import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MutableRefObject } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { MessageReaction, ReadCursor, User } from '../../types'
import type { MessagePage } from './conversation/types'
import { toCursorMap, useCursors } from './conversation/useCursors'
import { useHistory } from './conversation/useHistory'
import { useMessageStore } from './conversation/useMessageStore'
import { useMessageWrites } from './conversation/useMessageWrites'
import { useReactions } from './conversation/useReactions'
import { useResync } from './conversation/useResync'
import { useThreadUnread } from './conversation/useThreadUnread'

/**
 * Everything about the open conversation: ordered messages, reactions, read and
 * delivery positions and the writes that change them. Realtime events feed the
 * same state through the returned `apply*` functions.
 */
export function useConversation(
  activeId: string | null,
  socketRef: MutableRefObject<WebSocket | null>,
  onError: (message: string) => void,
  onNotificationsRead: () => void = () => {},
) {
  const activeIdRef = useRef<string | null>(activeId)
  useLayoutEffect(() => { activeIdRef.current = activeId })
  const [loadedConversationId, setLoadedConversationId] = useState<string | null>(null)
  const [profiles, setProfiles] = useState<Record<string, User>>({})
  // The people in the open conversation itself (profiles also keeps everyone seen in earlier ones).
  const [memberState, setMemberState] = useState<{ conversationId: string; members: User[] } | null>(null)

  const { messages, setMessages, historyWindowRef, mergeMessages, refreshAttachments } = useMessageStore(activeIdRef)
  const { threadUnread, setThreadUnread, refreshThreadRoot, setViewedThread, clearThreadUnread } = useThreadUnread(activeIdRef, setMessages)
  const { reactions, setReactions, pendingReactions, toggleReaction, replaceReactionsForMessages, applyReactionEvent, resetReactions } = useReactions(activeId, onError)
  const {
    readCursors, setReadCursors, openedReadState, setOpenedReadState, deliveryCursors, setDeliveryCursors,
    markedUnreadIn, markRead, markUnreadFrom, recordDelivered, applyReadCursor, applyDeliveryCursor, resetCursors,
  } = useCursors({ activeIdRef, socketRef, onError, onNotificationsRead })
  const resync = useResync({ activeIdRef, mergeMessages, replaceReactionsForMessages, recordDelivered, setThreadUnread, setReadCursors, setDeliveryCursors })
  const { setOlder, olderCursor, loadingOlder, loadOlder, jumpToMessage, jumpToLatest, resetHistory, viewingHistory, jumpLoading } = useHistory({
    activeId, activeIdRef, historyWindowRef, setMessages, setThreadUnread, replaceReactionsForMessages, resync, recordDelivered, markRead, onError,
  })
  const { replyTo, setReplyTo, send, edit, remove, resetWrites } = useMessageWrites({ activeId, activeIdRef, historyWindowRef, mergeMessages, markRead, jumpToLatest, onError })

  // Load the first page and positions whenever the open conversation changes.
  useEffect(() => {
    if (!activeId) return
    const openedId: string = activeId
    markedUnreadIn.current = null
    let alive = true
    Promise.all([
      api<MessagePage>(`/api/v1/conversations/${activeId}/messages?limit=50`),
      api<{ members: User[] }>(`/api/v1/conversations/${activeId}/members`),
      api<{ cursors: ReadCursor[] }>(`/api/v1/conversations/${activeId}/read-cursors`),
      api<{ cursors: ReadCursor[] }>(`/api/v1/conversations/${activeId}/delivery-cursors`),
    ])
      .then(async ([page, memberPage, cursorPage, deliveryPage]) => {
        if (!alive) return
        const chronological = [...page.messages].reverse()
        setMessages(chronological)
        setThreadUnread(page.thread_unread ?? {})
        setReactions({})
        setOlder({ conversationId: activeId, cursor: page.next_before })
        setProfiles((current) => ({ ...current, ...Object.fromEntries(memberPage.members.map((member) => [member.id, member])) }))
        setMemberState({ conversationId: activeId, members: memberPage.members })
        setReadCursors(toCursorMap(cursorPage.cursors))
        setOpenedReadState({ conversationId: openedId, cursors: toCursorMap(cursorPage.cursors) })
        setDeliveryCursors(toCursorMap(deliveryPage.cursors))
        setLoadedConversationId(activeId)
        if (chronological.length) {
          const messageIds = chronological.map((message) => message.id)
          const reactionPage = await api<{ reactions: MessageReaction[] }>(`/api/v1/conversations/${activeId}/reactions?message_ids=${messageIds.join(',')}`)
          if (!alive) return
          replaceReactionsForMessages(messageIds, reactionPage.reactions)
        }
        const latest = chronological.at(-1)?.sequence ?? 0
        if (latest > 0) {
          recordDelivered(latest)
          void markRead(latest)
        }
      })
      .catch((cause: unknown) => {
        if (!alive) return
        setLoadedConversationId(activeId)
        setMessages([])
        onError(errorMessage(cause, 'Could not load messages'))
      })
    return () => { alive = false }
  }, [activeId, markRead, recordDelivered, replaceReactionsForMessages, onError, markedUnreadIn, setMessages, setThreadUnread, setReactions, setOlder, setReadCursors, setOpenedReadState, setDeliveryCursors])

  const reset = useCallback(() => {
    setMessages([]); setLoadedConversationId(null); setProfiles({}); setMemberState(null)
    resetReactions(); resetCursors(); resetWrites(); resetHistory()
  }, [setMessages, resetReactions, resetCursors, resetWrites, resetHistory])

  const openedReadCursors = openedReadState?.conversationId === activeId ? openedReadState.cursors : null
  const members = useMemo(() => memberState?.conversationId === activeId ? memberState.members : [], [memberState, activeId])
  const activeMessages = useMemo(() => loadedConversationId === activeId ? messages : [], [loadedConversationId, activeId, messages])

  return {
    activeMessages,
    loading: activeId !== null && loadedConversationId !== activeId,
    olderCursor, loadingOlder, loadOlder,
    viewingHistory, jumpLoading, jumpToMessage, jumpToLatest,
    replyTo, setReplyTo,
    profiles, members, openedReadCursors,
    reactions, pendingReactions, toggleReaction, replaceReactionsForMessages, threadUnread, setViewedThread, clearThreadUnread,
    readCursors, deliveryCursors,
    send, edit, remove, markUnreadFrom,
    mergeMessages, markRead, recordDelivered, resync, refreshAttachments, refreshThreadRoot,
    applyReactionEvent, applyReadCursor, applyDeliveryCursor,
    activeIdRef, reset,
  }
}

export type ConversationState = ReturnType<typeof useConversation>
