import { Fragment, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { initial, shortId } from '../../lib/ids'
import { timeLabel } from '../../lib/format'
import { api, errorMessage } from '../../lib/api'
import { DocumentPreview } from './DocumentPreview'
import type { Message, MessageReaction, User } from '../../types'
import { renderMessageContent } from './markdown'
import { MessageActions } from './MessageActions'
import { ReactionChips } from './ReactionControls'
import { AttachmentPreview, isPreviewable } from './AttachmentPreview'
import { useDialogs } from '../../components/dialogs-context'
import type { VoiceHistoryItem } from '../voice/useVoiceHistory'
import { formatCallDuration, groupOutcomeSummary } from '../voice/callSummary'

const GROUPING_WINDOW_MS = 5 * 60 * 1000

type Props = {
  user: User
  title: string
  messages: Message[]
  /** The open conversation, so the list knows when it has switched to another. */
  conversationId?: string
  /** The caller's read position when the conversation opened; messages from others after it are "new". */
  readPositionAtOpen?: number | null
  voiceHistory?: VoiceHistoryItem[]
  highlightMessageId?: string | null
  hasMoreCalls?: boolean
  loadingOlderCalls?: boolean
  onLoadOlderCalls?: () => void
  loading: boolean
  olderCursor: number | null
  loadingOlder: boolean
  onLoadOlder: () => Promise<boolean>
  profiles: Record<string, User>
  reactions: Record<string, MessageReaction[]>
  pendingReactions: Record<string, boolean>
  readCursors: Record<string, number>
  deliveryCursors: Record<string, number>
  typingUserId: string | null
  onToggleReaction: (message: Message, emoji: string) => void
  onReply: (message: Message) => void
  onEdit: (message: Message) => void
  onDelete: (message: Message) => void
  onMarkUnread?: (message: Message) => void
  communityId?: string
  onThread?: (message: Message) => void
  onPin?: (message: Message) => void
  pinnedIds?: ReadonlySet<string>
  /** Unread replies per followed thread, keyed by root message id. */
  threadUnread?: Record<string, number>
}

/** One quiet word for the newest message you sent; counts only matter once more than one person is involved. */
const deliveryLabel = (deliveredTo: number, readBy: number) =>
  readBy > 0 ? (readBy > 1 ? `Seen by ${readBy}` : 'Seen') : deliveredTo > 0 ? (deliveredTo > 1 ? `Delivered to ${deliveredTo}` : 'Delivered') : 'Sent'

const countReached = (cursors: Record<string, number>, userId: string, sequence: number) =>
  Object.entries(cursors).filter(([reader, position]) => reader !== userId && position >= sequence).length

// eslint-disable-next-line max-lines-per-function -- predates the limit
export function MessageList({
  user, title, messages, conversationId, readPositionAtOpen = null, loading, olderCursor, loadingOlder, onLoadOlder, profiles, reactions, pendingReactions,
  readCursors, deliveryCursors, typingUserId, onToggleReaction, onReply, onEdit, onDelete, onMarkUnread, communityId, onThread, onPin, pinnedIds, threadUnread, voiceHistory = [], highlightMessageId, hasMoreCalls, loadingOlderCalls, onLoadOlderCalls,
}: Props) {
  const dialogs = useDialogs()
  const [reportStatus, setReportStatus] = useState('')
  const [downloadErrors, setDownloadErrors] = useState<Record<string, string>>({})
  const [downloadRequested, setDownloadRequested] = useState<Record<string, boolean>>({})
  async function report(message: Message) {
    const reason = await dialogs.prompt({ title: 'Report message', label: 'Why are you reporting this message?', multiline: true, maxLength: 1000, confirmLabel: 'Submit report' })
    if (!reason?.trim() || !communityId) return
    try {
      await api(`/api/v1/communities/${communityId}/reports`, { method: 'POST', body: JSON.stringify({ target_message_id: message.id, reason }) })
      setReportStatus('Report submitted to community moderators.')
    } catch { setReportStatus('Could not submit report. Please try again.') }
  }
  const scrollRef = useRef<HTMLDivElement | null>(null)
  const endRef = useRef<HTMLDivElement | null>(null)
  const heightBeforePrepend = useRef<number | null>(null)
  const highlightRef = useRef<string | null>(null)
  // The message last touched keeps its action buttons visible (essential on touch screens).
  const [activeId, setActiveId] = useState<string | null>(null)
  // The first message from someone else that was unread when the conversation opened; a divider sits above it.
  const firstUnreadId = readPositionAtOpen === null ? null : messages.find((item) => item.sequence > readPositionAtOpen && item.sender_id !== user.id && !item.deleted_at)?.id ?? null
  const lastOwnId = [...messages].reverse().find((item) => item.sender_id === user.id && !item.deleted_at)?.id
  const oldestMessage = messages[0]?.created_at
  const entries = [
    ...messages.map((message) => ({ kind: 'message' as const, at: message.created_at, message })),
    ...voiceHistory.filter((call) => olderCursor === null || !oldestMessage || call.created_at >= oldestMessage).map((call) => ({ kind: 'call' as const, at: call.created_at, call })),
  ].sort((a, b) => a.at.localeCompare(b.at))

  async function downloadAttachment(attachmentId: string) {
    setDownloadErrors((current) => ({ ...current, [attachmentId]: '' }))
    setDownloadRequested((current) => ({ ...current, [attachmentId]: false }))
    try {
      const result = await api<{ download_url: string }>(`/api/v1/attachments/${attachmentId}/download`)
      const destination = new URL(result.download_url)
      if (!['https:', 'http:'].includes(destination.protocol)) throw new Error('Invalid download link')
      const link = document.createElement('a')
      link.href = destination.href
      link.rel = 'noopener'
      document.body.append(link)
      link.click()
      link.remove()
      setDownloadRequested((current) => ({ ...current, [attachmentId]: true }))
    } catch (cause) { setDownloadErrors((current) => ({ ...current, [attachmentId]: `${errorMessage(cause, 'Could not start download')}. Try again.` })) }
  }

  // Keep the viewport anchored when older messages are prepended; otherwise follow new messages.
  useLayoutEffect(() => {
    const container = scrollRef.current
    if (container && heightBeforePrepend.current !== null) {
      container.scrollTop += container.scrollHeight - heightBeforePrepend.current
      heightBeforePrepend.current = null
    } else if (!highlightRef.current || !messages.some((message) => message.id === highlightRef.current)) {
      endRef.current?.scrollIntoView?.({ behavior: 'smooth', block: 'end' })
    }
  }, [messages, voiceHistory])

  // Bring a requested message (a search result) into view and flash it; new messages do not pull the view away meanwhile.
  useEffect(() => {
    highlightRef.current = highlightMessageId ?? null
    if (!highlightMessageId) return
    const row = Array.from(scrollRef.current?.querySelectorAll<HTMLElement>('[data-message-id]') ?? []).find((element) => element.dataset.messageId === highlightMessageId)
    row?.scrollIntoView?.({ behavior: 'auto', block: 'center' })
  }, [highlightMessageId, messages])

  // Opening a conversation with unread messages lands on the divider instead of the bottom, once per opening.
  const unreadScrolledFor = useRef<string | null>(null)
  useLayoutEffect(() => {
    if (loading) { unreadScrolledFor.current = null; return }
    if (!firstUnreadId || unreadScrolledFor.current === (conversationId ?? '')) return
    unreadScrolledFor.current = conversationId ?? ''
    scrollRef.current?.querySelector('[data-unread-divider]')?.scrollIntoView?.({ behavior: 'auto', block: 'start' })
  }, [loading, firstUnreadId, conversationId])

  async function loadOlder() {
    heightBeforePrepend.current = scrollRef.current?.scrollHeight ?? null
    if (!await onLoadOlder()) heightBeforePrepend.current = null
  }

  return (
    <div className="message-scroll" ref={scrollRef} role="log" aria-label={`Messages in ${title}`} aria-live="polite" aria-relevant="additions" aria-busy={loading}>
      {reportStatus && <p role="status">{reportStatus}</p>}
      {hasMoreCalls && onLoadOlderCalls && voiceHistory.length > 0 && (olderCursor === null || !oldestMessage || (voiceHistory[voiceHistory.length - 1]?.created_at ?? '') > oldestMessage) && <button className="load-older-button" onClick={onLoadOlderCalls} disabled={loadingOlderCalls}>{loadingOlderCalls ? 'Loading earlier calls…' : 'Load earlier calls'}</button>}
      {olderCursor !== null && <button className="load-older-button" onClick={() => void loadOlder()} disabled={loadingOlder}>{loadingOlder ? 'Loading older messages…' : 'Load older messages'}</button>}
      {olderCursor === null && <div className="history-start"><span className="history-line" /><span>THIS IS THE BEGINNING</span><span className="history-line" /></div>}
      {loading
        ? <div className="message-placeholder">Loading messages…</div>
        : entries.length === 0
          ? <div className="message-placeholder"><span className="empty-glyph">◌</span><strong>A fresh conversation</strong><span>Send a message to get things started.</span></div>
          : entries.map((entry, index) => {
            if (entry.kind === 'call') {
              const call = entry.call
              const who = call.caller_id === user.id ? 'You' : call.caller_username
              const label = call.status === 'calling' ? 'Voice call started' : call.status === 'answered' ? 'Voice call answered' : call.status === 'declined' ? 'Voice call declined' : call.status === 'missed' ? 'Missed voice call' : 'Voice call unanswered'
              const duration = formatCallDuration(call.duration_secs)
              const summary = groupOutcomeSummary(call)
              return <div className="call-history-row" key={`call-${call.id}`}><span aria-hidden="true">☎</span><span><strong>{label}</strong><small>{who} · {timeLabel(call.created_at)}{duration ? ` · ${duration}` : ''}</small>{summary && <small>{summary}</small>}</span></div>
            }
            const message = entry.message
            const own = message.sender_id === user.id
            const authorName = message.webhook_name ?? (message.sender_id ? profiles[message.sender_id]?.username : undefined)
            const preceding = entries[index - 1]
            const prior = preceding?.kind === 'message' ? preceding.message : undefined
            const grouped = prior?.sender_id === message.sender_id && prior?.webhook_name === message.webhook_name && new Date(message.created_at).getTime() - new Date(prior.created_at).getTime() < GROUPING_WINDOW_MS
            const deliveredTo = countReached(deliveryCursors, user.id, message.sequence)
            const readBy = countReached(readCursors, user.id, message.sequence)
            const quoted = message.reply_to_message_id ? messages.find((item) => item.id === message.reply_to_message_id) : undefined
            return (
              <Fragment key={message.id}>
              {message.id === firstUnreadId && <div className="unread-divider" role="separator" aria-label="New messages" data-unread-divider><span>New messages</span></div>}
              <article className={`message-row ${own ? 'own' : ''} ${grouped ? 'grouped' : ''} ${activeId === message.id ? 'active' : ''} ${highlightMessageId === message.id ? 'search-hit' : ''}`} data-message-id={message.id} onClick={() => setActiveId(message.id)}>
                <div className="message-avatar">{own ? initial(user.username) : initial(authorName ?? '?')}</div>
                <div className="message-content">
                  {pinnedIds?.has(message.id) && <small className="pinned-message-label">Pinned message</small>}
                  {!grouped && (
                    <div className="message-meta">
                      <strong>{own ? user.username : (authorName ?? `Member ${shortId(message.sender_id ?? '')}`)}</strong>
                      {message.webhook_name && <span className="bot-badge">Bot</span>}
                      <time>{timeLabel(message.created_at)}</time>
                    </div>
                  )}
                  {onThread && message.thread_root_id && message.also_in_channel && <button type="button" className="text-button" onClick={() => onThread(message)}>Replied in a thread</button>}
                  {message.reply_to_message_id && <blockquote className="reply-quote">{quoted?.content ?? 'Original message'}</blockquote>}
                  <div className="message-body">{renderMessageContent(message, profiles)}</div>
                  {onThread && (message.reply_count ?? 0) > 0 && <button className="text-button thread-summary" type="button" onClick={() => onThread(message)}>{message.reply_count} {message.reply_count === 1 ? 'reply' : 'replies'}{message.last_reply_at ? ` · last reply ${timeLabel(message.last_reply_at)}` : ''}{threadUnread?.[message.id] ? <strong className="thread-new"> · {threadUnread[message.id]} new</strong> : null}</button>}
                  {!message.deleted_at && Boolean(message.attachments?.length) && <ul className="message-attachments" aria-label="Message attachments">
                    {message.attachments?.map((attachment) => <li key={attachment.id}>
                      {isPreviewable(attachment) && <AttachmentPreview attachment={attachment} />}
                      <span className="attachment-file-mark" aria-hidden="true">↗</span>
                      <span><strong>{attachment.file_name}</strong><small>{attachment.media_type} · {(attachment.byte_size / 1024 / 1024).toFixed(1)} MB</small></span>
                      {(attachment.media_type === 'text/plain' || attachment.media_type === 'application/pdf') && <DocumentPreview attachment={attachment} />}
                      <button type="button" onClick={() => void downloadAttachment(attachment.id)} aria-label={`Download ${attachment.file_name}`}>Download</button>
                      {downloadErrors[attachment.id] && <span className="attachment-error" role="alert">{downloadErrors[attachment.id]}</span>}
                      {downloadRequested[attachment.id] && <span className="attachment-download-status" role="status">Download requested. Check your browser downloads for progress or errors.</span>}
                    </li>)}
                  </ul>}
                  {!message.deleted_at && <ReactionChips message={message} reactions={reactions[message.id]} pending={pendingReactions} onToggle={onToggleReaction} />}
                  {(message.edited_at || message.id === lastOwnId) && (
                    <div className="message-status">
                      {message.edited_at && <small>edited</small>}
                      {message.id === lastOwnId && <small>{deliveryLabel(deliveredTo, readBy)}</small>}
                    </div>
                  )}
                  {!message.deleted_at && (
                    <MessageActions
                      message={message} own={own} reactions={reactions[message.id]} pendingReactions={pendingReactions}
                      onToggleReaction={onToggleReaction} onReply={onReply} onEdit={onEdit} onDelete={onDelete} onMarkUnread={onMarkUnread}
                      onThread={onThread}
                      onPin={onPin} pinned={pinnedIds?.has(message.id)}
                      onReport={communityId && !own ? () => void report(message) : undefined}
                    />
                  )}
                </div>
              </article>
              </Fragment>
            )
          })}
      <div ref={endRef} />
      {typingUserId && <div className="typing-indicator" role="status">{profiles[typingUserId]?.username ?? 'A member'} is typing…</div>}
    </div>
  )
}
