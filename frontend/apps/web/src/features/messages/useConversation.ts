import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MutableRefObject } from 'react'
import { api, errorMessage } from '../../lib/api'
import { mergeBySequence } from '../../lib/format'
import { uuid7 } from '../../lib/ids'
import { useDialogs } from '../../components/dialogs-context'
import type { Message, MessageReaction, ReadCursor, User } from '../../types'

const toCursorMap = (cursors: ReadCursor[]) => Object.fromEntries(cursors.map((cursor) => [cursor.user_id, cursor.sequence]))

/**
 * Everything about the open conversation: ordered messages, reactions, read and
 * delivery positions and the writes that change them. Realtime events feed the
 * same state through the returned `apply*` functions.
 */
// eslint-disable-next-line max-lines-per-function -- predates the limit
export function useConversation(
  activeId: string | null,
  socketRef: MutableRefObject<WebSocket | null>,
  onError: (message: string) => void,
  onNotificationsRead: () => void = () => {},
) {
  const dialogs = useDialogs()
  const [messages, setMessages] = useState<Message[]>([])
  const [loadedConversationId, setLoadedConversationId] = useState<string | null>(null)
  const [older, setOlder] = useState<{ conversationId: string | null; cursor: number | null }>({ conversationId: null, cursor: null })
  const [loadingOlder, setLoadingOlder] = useState(false)
  const [reply, setReplyTo] = useState<Message | null>(null)
  const [profiles, setProfiles] = useState<Record<string, User>>({})
  // The people in the open conversation itself (profiles also keeps everyone seen in earlier ones).
  const [memberState, setMemberState] = useState<{ conversationId: string; members: User[] } | null>(null)
  const [threadUnread, setThreadUnread] = useState<Record<string, number>>({})
  const viewedThread = useRef<string | null>(null)
  const [reactions, setReactions] = useState<Record<string, MessageReaction[]>>({})
  const [pendingReactions, setPendingReactions] = useState<Record<string, boolean>>({})
  const [readCursors, setReadCursors] = useState<Record<string, number>>({})
  // Everyone's read positions as they were when the conversation opened, before this device moved its own: where "new messages" begin.
  const [openedReadState, setOpenedReadState] = useState<{ conversationId: string; cursors: Record<string, number> } | null>(null)
  const [deliveryCursors, setDeliveryCursors] = useState<Record<string, number>>({})
  const activeIdRef = useRef<string | null>(activeId)
  useLayoutEffect(() => { activeIdRef.current = activeId })
  // Both belong to the conversation they were set in; derive instead of resetting in an effect.
  const olderCursor = older.conversationId === activeId ? older.cursor : null
  const replyTo = reply?.conversation_id === activeId ? reply : null
  const seenReactionEventIds = useRef(new Set<string>())
  const pendingSend = useRef<{ key: string; id: string } | null>(null)
  const historyWindow = useRef<{ conversationId: string; upper: number } | null>(null)
  const historyRequest = useRef(0)
  const historySession = useMemo(() => ({ conversationId: activeId }), [activeId])
  const [historicalSession, setHistoricalSession] = useState<object | null>(null)
  const [loadingSession, setLoadingSession] = useState<object | null>(null)
  const jumpLoading = loadingSession === historySession && activeId !== null
  useLayoutEffect(() => {
    historyWindow.current = null
    historyRequest.current++
  }, [activeId])

  const mergeMessages = useCallback((incoming: Message[]) => {
    if (!incoming.length) return
    setMessages((current) => {
      const window = historyWindow.current
      if (!window) return mergeBySequence(current, incoming)
      const existing = new Set(current.map((message) => message.id))
      return mergeBySequence(current, incoming.filter((message) => message.conversation_id === window.conversationId && (message.sequence <= window.upper || existing.has(message.id))))
    })
  }, [])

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
  }, [])

  /** Marks the thread open in the side panel, so live updates do not flag it unread. */
  const setViewedThread = useCallback((rootId: string | null) => { viewedThread.current = rootId }, [])
  const clearThreadUnread = useCallback((rootId: string) => {
    setThreadUnread((current) => rootId in current ? Object.fromEntries(Object.entries(current).filter(([id]) => id !== rootId)) : current)
  }, [])

  const refreshAttachments = useCallback(async (messageId: string) => {
    const conversationId = activeIdRef.current
    if (!conversationId) return
    try {
      const result = await api<{ attachments: NonNullable<Message['attachments']> }>(`/api/v1/conversations/${conversationId}/messages/${messageId}/attachments`)
      if (activeIdRef.current === conversationId) setMessages((current) => current.map((message) => message.id === messageId ? { ...message, attachments: result.attachments } : message))
    } catch { /* Reconnect history fetches attachment metadata again. */ }
  }, [])

  const replaceReactionsForMessages = useCallback((messageIds: string[], incoming: MessageReaction[]) => {
    setReactions((current) => {
      const next = { ...current }
      for (const id of messageIds) delete next[id]
      for (const reaction of incoming) next[reaction.message_id] = [...(next[reaction.message_id] ?? []), reaction]
      return next
    })
  }, [])

  const updateReactionCount = useCallback((messageId: string, emoji: string, added: boolean) => {
    setReactions((current) => {
      const messageReactions = [...(current[messageId] ?? [])]
      const index = messageReactions.findIndex((reaction) => reaction.emoji === emoji)
      if (index < 0 && added) {
        messageReactions.push({ message_id: messageId, emoji, count: 1, reacted_by_me: false })
      } else if (index >= 0) {
        const existing = messageReactions[index]!
        const count = existing.count + (added ? 1 : -1)
        if (count <= 0) messageReactions.splice(index, 1)
        else messageReactions[index] = { ...existing, count }
      }
      return { ...current, [messageId]: messageReactions }
    })
  }, [])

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
  }, [onNotificationsRead])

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
  }, [onNotificationsRead, onError])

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
  }, [socketRef])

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
  }, [mergeMessages, replaceReactionsForMessages, recordDelivered])

  /** Applies a reaction event once, ignoring replays of the same event id. */
  const applyReactionEvent = useCallback((eventId: string, messageId: string, emoji: string, added: boolean) => {
    const seen = seenReactionEventIds.current
    if (seen.has(eventId)) return
    seen.add(eventId)
    if (seen.size > 1024) seen.delete(seen.values().next().value!)
    updateReactionCount(messageId, emoji, added)
  }, [updateReactionCount])

  const applyReadCursor = useCallback((userId: string, sequence: number) => setReadCursors((current) => ({ ...current, [userId]: sequence })), [])
  const applyDeliveryCursor = useCallback((userId: string, sequence: number) => setDeliveryCursors((current) => ({ ...current, [userId]: sequence })), [])

  // Load the first page and positions whenever the open conversation changes.
  useEffect(() => {
    if (!activeId) return
    const openedId: string = activeId
    markedUnreadIn.current = null
    let alive = true
    Promise.all([
      api<{ messages: Message[]; next_before: number | null; thread_unread?: Record<string, number> }>(`/api/v1/conversations/${activeId}/messages?limit=50`),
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
  }, [activeId, markRead, recordDelivered, replaceReactionsForMessages, onError])

  /** Resolves true when an older page was loaded. */
  const loadOlder = useCallback(async (): Promise<boolean> => {
    if (!activeId || olderCursor === null || loadingOlder) return false
    setLoadingOlder(true)
    const request = historyRequest.current
    try {
      const page = await api<{ messages: Message[]; next_before: number | null; thread_unread?: Record<string, number> }>(`/api/v1/conversations/${activeId}/messages?before_sequence=${olderCursor}&limit=50`)
      if (request !== historyRequest.current || activeIdRef.current !== activeId) return false
      setMessages((current) => mergeBySequence(current, page.messages))
      setThreadUnread((current) => ({ ...current, ...page.thread_unread }))
      setOlder({ conversationId: activeId, cursor: page.next_before })
      return true
    } catch (cause) {
      onError(errorMessage(cause, 'Could not load older messages'))
      return false
    } finally { setLoadingOlder(false) }
  }, [activeId, olderCursor, loadingOlder, onError])

  /** Load one bounded historical page, without presenting it as adjacent to recent history. */
  const jumpToMessage = useCallback(async (message: Pick<Message, 'id' | 'conversation_id' | 'sequence'>): Promise<boolean> => {
    const id = activeIdRef.current
    if (!id || message.conversation_id !== id) return false
    const request = ++historyRequest.current
    setLoadingSession(historySession)
    try {
      const page = await api<{ messages: Message[]; next_before: number | null; thread_unread?: Record<string, number> }>(`/api/v1/conversations/${id}/messages?before_sequence=${message.sequence + 1}&limit=50`)
      if (request !== historyRequest.current || activeIdRef.current !== id) return false
      if (!page.messages.some((item) => item.id === message.id && !item.deleted_at)) {
        onError('Could not find that message. It may have been deleted or is no longer available.')
        return false
      }
      historyWindow.current = { conversationId: id, upper: message.sequence }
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
  }, [onError, replaceReactionsForMessages, historySession])

  const jumpToLatest = useCallback(async (): Promise<boolean> => {
    const id = activeIdRef.current
    if (!id) return false
    const request = ++historyRequest.current
    setLoadingSession(historySession)
    try {
      const page = await api<{ messages: Message[]; next_before: number | null; thread_unread?: Record<string, number> }>(`/api/v1/conversations/${id}/messages?limit=50`)
      if (request !== historyRequest.current || activeIdRef.current !== id) return false
      historyWindow.current = null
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
  }, [onError, replaceReactionsForMessages, resync, historySession, recordDelivered, markRead])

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
      if (historyWindow.current?.conversationId === activeId) void jumpToLatest()
      void markRead(result.message.sequence)
    } catch (cause) {
      if (activeIdRef.current === activeId) onError(errorMessage(cause, 'Message could not be sent'))
      throw cause
    }
  }, [activeId, replyTo, mergeMessages, markRead, onError, jumpToLatest])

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

  const toggleReaction = useCallback(async (message: Message, emoji: string) => {
    const key = `${message.id}:${emoji}`
    if (pendingReactions[key] || !activeId) return
    const existing = reactions[message.id]?.find((reaction) => reaction.emoji === emoji)
    const method = existing?.reacted_by_me ? 'DELETE' : 'PUT'
    setPendingReactions((current) => ({ ...current, [key]: true }))
    try {
      const result = await api<{ reactions: MessageReaction[] }>(`/api/v1/conversations/${activeId}/messages/${message.id}/reactions`, { method, body: JSON.stringify({ emoji }) })
      replaceReactionsForMessages([message.id], result.reactions)
    } catch (cause) {
      onError(errorMessage(cause, 'Could not update reaction'))
    } finally {
      setPendingReactions((current) => { const next = { ...current }; delete next[key]; return next })
    }
  }, [activeId, pendingReactions, reactions, replaceReactionsForMessages, onError])

  const reset = useCallback(() => {
    setMessages([]); setLoadedConversationId(null); setProfiles({}); setMemberState(null); setOpenedReadState(null); setReactions({})
    setPendingReactions({}); setReadCursors({}); setDeliveryCursors({}); setReplyTo(null); pendingSend.current = null
    setOlder({ conversationId: null, cursor: null }); seenReactionEventIds.current.clear()
    historyWindow.current = null; historyRequest.current++; setHistoricalSession(null); setLoadingSession(null)
  }, [])

  const openedReadCursors = openedReadState?.conversationId === activeId ? openedReadState.cursors : null
  const members = useMemo(() => memberState?.conversationId === activeId ? memberState.members : [], [memberState, activeId])
  const activeMessages = useMemo(() => loadedConversationId === activeId ? messages : [], [loadedConversationId, activeId, messages])

  return {
    activeMessages,
    loading: activeId !== null && loadedConversationId !== activeId,
    olderCursor, loadingOlder, loadOlder,
    viewingHistory: historicalSession === historySession && activeId !== null, jumpLoading, jumpToMessage, jumpToLatest,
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
