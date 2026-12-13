import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import { mergeBySequence } from '../../lib/format'
import { uuid7 } from '../../lib/ids'
import type { Message, MessageReaction, User } from '../../types'
import { MessageComposer } from './MessageComposer'
import { MessageList } from './MessageList'
import type { ConversationState } from './useConversation'
import { useForumPost } from '../forum/useForumPost'

type ThreadResponse = { root: Message; replies: Message[]; next_before: number | null; read_sequence: number | null; following?: boolean }

export function ThreadPanel({ user, conversationId, rootId, readOnly, communityId, forumChannelId, conversation, onClose, onPin, pinnedIds, jump }: {
  user: User; conversationId: string; rootId: string; readOnly: boolean; communityId?: string; forumChannelId?: string
  conversation: ConversationState; onClose: () => void; onPin?: (message: Message) => void; pinnedIds?: ReadonlySet<string>; jump?: { id: string; sequence: number }
}) {
  const [alsoInChannel, setAlsoInChannel] = useState(false)
  const [following, setFollowing] = useState(false)
  const [followPending, setFollowPending] = useState(false)
  const [root, setRoot] = useState<Message | null>(null)
  const [replies, setReplies] = useState<Message[]>([])
  const [cursor, setCursor] = useState<number | null>(null)
  const [loading, setLoading] = useState(true)
  const [loadingOlder, setLoadingOlder] = useState(false)
  const [viewingHistory, setViewingHistory] = useState(Boolean(jump))
  const [error, setError] = useState('')
  const [unavailable, setUnavailable] = useState(false)
  const [isMobile, setIsMobile] = useState(() => window.matchMedia?.('(max-width: 700px)').matches ?? false)
  const [quote, setQuote] = useState<Message | null>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  const panel = useRef<HTMLElement>(null)
  const opener = useRef(document.activeElement)
  const request = useRef(0)
  const initialized = useRef(false)
  const jumped = useRef<string | null>(null)
  const historicalUpper = useRef<number | null>(jump?.sequence ?? null)
  const initialJump = useRef(jump)
  const retry = useRef<{ key: string; id: string } | null>(null)
  const path = `/api/v1/conversations/${conversationId}/messages/${rootId}/thread`
  const replaceReactions = conversation.replaceReactionsForMessages
  const refreshRoot = conversation.refreshThreadRoot
  const setViewed = conversation.setViewedThread
  const clearUnread = conversation.clearThreadUnread
  // The post changes when its message is edited or closed, or a reply arrives.
  const forum = useForumPost(forumChannelId, rootId, conversation.activeMessages.find((message) => message.id === rootId))
  const closed = forum.post?.closed ?? false

  useEffect(() => {
    setViewed(viewingHistory ? null : rootId)
    return () => setViewed(null)
  }, [rootId, setViewed, viewingHistory])

  useLayoutEffect(() => {
    heading.current?.focus()
    const previous = opener.current
    return () => { if (previous instanceof HTMLElement && previous.isConnected) previous.focus() }
  }, [])
  useEffect(() => {
    const media = window.matchMedia?.('(max-width: 700px)')
    if (!media) return
    const update = () => setIsMobile(media.matches)
    media.addEventListener('change', update)
    return () => media.removeEventListener('change', update)
  }, [])
  useEffect(() => {
    const keyboard = (event: KeyboardEvent) => {
      if (Array.from(document.querySelectorAll('[role="dialog"][aria-modal="true"]')).some((dialog) => dialog !== panel.current)) return
      if (event.key === 'Escape' && !event.defaultPrevented) { event.preventDefault(); onClose(); return }
      if (event.key !== 'Tab' || !window.matchMedia?.('(max-width: 700px)').matches || !panel.current) return
      const items = Array.from(panel.current.querySelectorAll<HTMLElement>('button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex="0"]'))
      const first = items[0], last = items.at(-1)
      if (!first || !last) { event.preventDefault(); return }
      if (event.shiftKey && (document.activeElement === first || !panel.current.contains(document.activeElement))) { event.preventDefault(); last.focus() }
      else if (!event.shiftKey && (document.activeElement === last || !panel.current.contains(document.activeElement))) { event.preventDefault(); first.focus() }
    }
    window.addEventListener('keydown', keyboard)
    return () => window.removeEventListener('keydown', keyboard)
  }, [onClose])

  const load = useCallback(async (before?: number, replacement?: 'history' | 'latest', expectedId?: string) => {
    const generation = ++request.current
    try {
      const result = await api<ThreadResponse>(`${path}?limit=50${before ? `&before_sequence=${before}` : ''}`)
      if (generation !== request.current) return false
      if (expectedId && !result.replies.some((reply) => reply.id === expectedId && !reply.deleted_at)) {
        setError('Could not find that reply. It may have been deleted or is no longer available.')
        setUnavailable(true)
        return false
      }
      setFollowing(result.following ?? (result.read_sequence !== null || result.root.sender_id === user.id))
      setRoot(result.root)
      if (replacement) {
        historicalUpper.current = replacement === 'history' ? (before ?? 1) - 1 : null
        setViewingHistory(replacement === 'history')
        setReplies(mergeBySequence([], result.replies))
      } else {
        setReplies((current) => {
          const upper = historicalUpper.current
          if (upper === null) return mergeBySequence(current, result.replies)
          const existing = new Set(current.map((reply) => reply.id))
          return mergeBySequence(current, result.replies.filter((reply) => reply.sequence <= upper || existing.has(reply.id)))
        })
      }
      if (before !== undefined || replacement === 'latest' || !initialized.current) { setCursor(result.next_before); initialized.current = true }
      setError('')
      setUnavailable(false)
      const ids = [result.root.id, ...result.replies.map((message) => message.id)]
      if (ids.length) {
        const reactions = await api<{ reactions: MessageReaction[] }>(`/api/v1/conversations/${conversationId}/reactions?message_ids=${ids.join(',')}`)
        if (generation === request.current) replaceReactions(ids, reactions.reactions)
      }
      const latest = Math.max(0, ...result.replies.map((message) => message.sequence))
      if (latest && historicalUpper.current === null && (result.following ?? (result.read_sequence !== null || result.root.sender_id === user.id))) void api(`${path}/read`, { method: 'PUT', body: JSON.stringify({ sequence: latest }) }).then(() => { clearUnread(rootId); window.dispatchEvent(new Event('rustchat:thread-inbox-updated')) }).catch(() => {})
      return true
    } catch (cause) { if (generation === request.current) { setError(errorMessage(cause, 'Could not load thread')); setUnavailable(true) }; return false }
    finally { if (generation === request.current) setLoading(false) }
  }, [path, conversationId, rootId, replaceReactions, clearUnread, user.id])

  useEffect(() => {
    // Loading starts from a resolved promise, not synchronously, so the effect itself sets no state.
    const target = initialJump.current
    if (target) jumped.current = target.id
    void Promise.resolve().then(() => target ? load(target.sequence + 1, 'history', target.id) : load())
    const update = (event: Event) => { const detail = (event as CustomEvent<{ root: string; conversation: string }>).detail; if (detail.root === rootId && detail.conversation === conversationId) void load() }
    const reconnect = () => { void load() }
    window.addEventListener('rustchat:thread-updated', update)
    window.addEventListener('rustchat:thread-reconnected', reconnect)
    return () => { request.current += 1; window.removeEventListener('rustchat:thread-updated', update); window.removeEventListener('rustchat:thread-reconnected', reconnect) }
  }, [load, rootId, conversationId])

  useEffect(() => {
    if (!jump || loading || jumped.current === jump.id) return
    jumped.current = jump.id
    if (!replies.some((reply) => reply.id === jump.id && !reply.deleted_at)) void Promise.resolve().then(() => load(jump.sequence + 1, 'history', jump.id))
  }, [jump, loading, replies, load])

  async function toggleFollow() {
    setFollowPending(true)
    try {
      await api(`${path}/follow`, { method: 'PUT', body: JSON.stringify({ following: !following }) })
      setFollowing(!following)
      window.dispatchEvent(new Event('rustchat:thread-inbox-updated'))
      if (following) clearUnread(rootId)
    } catch (cause) { setError(errorMessage(cause, 'Could not update thread following')) }
    finally { setFollowPending(false) }
  }
  async function older() {
    if (!cursor || loadingOlder) return false
    setLoadingOlder(true)
    try { return await load(cursor) } finally { setLoadingOlder(false) }
  }
  async function send(content: string, attachments: string[], draftClear?: { userId: string; revision?: number; content?: string; replyToId?: string | null }, clientMessageId?: string) {
    const replyId = draftClear && 'replyToId' in draftClear ? draftClear.replyToId ?? null : quote?.id ?? null
    const key = JSON.stringify([content, attachments, replyId, alsoInChannel])
    if (retry.current?.key !== key || (clientMessageId && retry.current.id !== clientMessageId)) retry.current = { key, id: clientMessageId ?? uuid7() }
    try {
      const result = await api<{ message: Message }>(`/api/v1/conversations/${conversationId}/messages`, { method: 'POST', body: JSON.stringify({ client_message_id: retry.current.id, thread_root_id: rootId, also_in_channel: alsoInChannel, reply_to_message_id: replyId, content, attachment_ids: attachments, ...(draftClear ? { expected_user_id: draftClear.userId, draft_revision: draftClear.revision, draft_content: draftClear.content } : {}) }) })
      retry.current = null
      setQuote((current) => current?.id === replyId ? null : current)
      setAlsoInChannel(false)
      if (historicalUpper.current === null) setReplies((current) => mergeBySequence(current, [result.message]))
      await load(undefined, historicalUpper.current === null ? undefined : 'latest')
      void refreshRoot(rootId)
    } catch (cause) { setError(errorMessage(cause, 'Could not send reply')); throw cause }
  }

  return <aside ref={panel} className="thread-panel" role={isMobile ? 'dialog' : 'region'} aria-modal={isMobile ? true : undefined} aria-labelledby="thread-heading">
    <header className="thread-header"><h2 id="thread-heading" ref={heading} tabIndex={-1}>{forum.post?.title ?? 'Thread'}</h2>{forum.post?.can_close && <button type="button" className="thread-action" disabled={forum.pending} onClick={() => void forum.setClosed(!closed)}>{closed ? 'Reopen' : 'Close to replies'}</button>}<button type="button" className="thread-action" disabled={!root || followPending || unavailable} onClick={() => void toggleFollow()}>{following ? 'Unfollow' : 'Follow'}</button><button type="button" onClick={onClose} aria-label="Close thread">×</button></header>
    {viewingHistory && <div className="history-navigation" role="status"><span>Viewing earlier replies</span><button type="button" onClick={() => void load(undefined, 'latest')}>Jump to latest</button></div>}
    {error && <p role="alert">{error} {unavailable && <button type="button" onClick={() => void (jump ? load(jump.sequence + 1, 'history', jump.id) : load())}>Retry</button>}</p>}
    {root && <MessageList user={user} title="thread" messages={[root, ...replies]} loading={loading} olderCursor={cursor} loadingOlder={loadingOlder} onLoadOlder={older} profiles={conversation.profiles} reactions={conversation.reactions} pendingReactions={conversation.pendingReactions} readCursors={{}} deliveryCursors={{}} typingUserId={null} communityId={communityId} highlightMessageId={jump?.id}
      onToggleReaction={(message, emoji) => void conversation.toggleReaction(message, emoji)} onReply={setQuote} onPin={onPin} pinnedIds={pinnedIds}
      onEdit={(message) => void conversation.edit(message).then(() => load())} onDelete={(message) => void conversation.remove(message).then(() => load())} />}
    {!root && loading && <p role="status">Loading thread…</p>}
    {forum.error && <p role="alert">{forum.error}</p>}
    {closed && <p className="forum-closed-note" role="status">This post is closed to new replies.</p>}
    {communityId && !forumChannelId && <label className="thread-channel-option"><input type="checkbox" checked={alsoInChannel} onChange={(event) => setAlsoInChannel(event.target.checked)} disabled={readOnly || unavailable} /> Also send to channel</label>}
    <MessageComposer key={`${user.id}:${rootId}`} userId={user.id} conversationId={conversationId} threadRootId={rootId} sendContext={alsoInChannel ? 'channel' : 'thread'} placeholder="Reply in thread" readOnly={readOnly || closed || !root || unavailable} members={conversation.members.filter((member) => member.id !== user.id)} replyTo={quote} replyAuthor={quote?.sender_id ? conversation.profiles[quote.sender_id]?.username ?? 'member' : quote?.webhook_name ?? ''} onCancelReply={() => setQuote(null)} onSend={send} onTyping={() => {}} />
  </aside>
}
