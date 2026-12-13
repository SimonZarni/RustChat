import { useCallback, useState } from 'react'
import type { Message, User } from '../../types'
import { createPortal } from 'react-dom'
import { MessageComposer } from './MessageComposer'
import { MessageList } from './MessageList'
import type { ConversationState } from './useConversation'
import type { VoiceHistoryItem } from '../voice/useVoiceHistory'
import { ThreadPanel } from './ThreadPanel'
import { ForumPanel } from '../forum/ForumPanel'
import { PinnedMessages } from './PinnedMessages'
import { usePinnedMessages } from './usePinnedMessages'
import { SharedFiles } from './SharedFiles'

const NO_CALLS: VoiceHistoryItem[] = []

type Props = {
  user: User
  /** Null when nothing is selected. */
  active: { id: string; title: string; subtitle: string; avatar: string; placeholder: string; readOnly: boolean; voiceCapable: boolean; communityId?: string; threadCapable?: boolean; forumChannelId?: string } | null
  hiddenOnMobile: boolean
  /** A message to scroll to and flash, for example after opening a search result. */
  highlightMessageId?: string | null
  /** The thread open beside the conversation, if any. The shell owns it so search results and notifications can open one. */
  thread?: { conversation: string; root: string; jump?: { id: string; sequence: number } } | null
  onThreadChange?: (thread: { conversation: string; root: string } | null) => void
  onOpenPinned?: (message: Pick<Message, 'id' | 'conversation_id' | 'sequence' | 'thread_root_id'>) => void
  /** Set while a full-page view (settings) covers the chat so it cannot be reached by keyboard or screen reader. */
  inert?: boolean
  connected: boolean
  error: string
  onDismissError: () => void
  onBack: () => void
  /** Called after the conversation was marked unread, so the app can close it and show the unread badge in the list. */
  onMarkedUnread?: () => void
  onStart: () => void
  onStartVoice: () => void
  startingVoice?: boolean
  voiceHistory: VoiceHistoryItem[]
  hasMoreCalls?: boolean
  loadingOlderCalls?: boolean
  onLoadOlderCalls?: () => void
  conversation: ConversationState
  typingUserId: string | null
  onTyping: (active: boolean) => void
}

export function ChatPanel({ user, active, hiddenOnMobile, highlightMessageId, thread, onThreadChange, onOpenPinned, inert, connected, error, onDismissError, onBack, onMarkedUnread, onStart, onStartVoice, startingVoice, voiceHistory, hasMoreCalls, loadingOlderCalls, onLoadOlderCalls, conversation, typingUserId, onTyping }: Props) {
  const openedThread = active?.threadCapable && thread?.conversation === active.id ? thread : null
  const pins = usePinnedMessages(active?.id)
  const [pinsOpenFor, setPinsOpenFor] = useState<string | null>(null)
  const [filesOpenFor, setFilesOpenFor] = useState<string | null>(null)
  const showPins = Boolean(active && pinsOpenFor === active.id)
  const closePins = useCallback(() => setPinsOpenFor(null), [])
  const closeFiles = useCallback(() => setFilesOpenFor(null), [])
  return (
    <section className={`chat-panel ${hiddenOnMobile ? 'mobile-hidden' : ''}`} inert={inert}>
      <header className="chat-header">
        {active ? (
          <>
            <button className="mobile-back" onClick={onBack} aria-label="Back to conversations">←</button>
            <div className="chat-title-avatar">{active.avatar}</div>
            <div className="chat-title"><h2>{active.title}</h2><p>{active.subtitle}</p></div>
            <div className="connection-status" role="status" aria-live="polite">
              <span className={connected ? 'status-dot online' : 'status-dot'} />{connected ? 'Live' : 'Reconnecting'}
            </div>
            {active.voiceCapable && <button className="voice-start-button" disabled={startingVoice} onClick={onStartVoice} aria-label="Start voice call" title="Start voice call">◖ Voice</button>}
            <button type="button" className="voice-start-button" onClick={() => { setPinsOpenFor(active.id); void pins.reload() }} title="Pinned messages">Pins{pins.messages.length ? ` (${pins.messages.length})` : ''}</button>
            <button type="button" className="voice-start-button" onClick={() => setFilesOpenFor(active.id)}>Files</button>
            <button className="more-button" aria-label="Conversation details">···</button>
          </>
        ) : (
          <div className="chat-title"><h2>Your messages</h2><p>A space for thoughtful conversations</p></div>
        )}
      </header>
      {error && createPortal(<div className="inline-error global-error" role="alert">{error}<button onClick={onDismissError} aria-label="Dismiss">×</button></div>, document.body)}
      {pins.error && <div className="inline-error" role="alert">{pins.error} <button type="button" onClick={() => void pins.reload()}>Retry</button></div>}
      {active?.forumChannelId ? (
        <ForumPanel key={active.id} channelId={active.forumChannelId} readOnly={active.readOnly} profiles={conversation.profiles} changed={conversation.activeMessages} openPostId={openedThread?.root} requestedPostId={highlightMessageId} onOpenPost={(root) => onThreadChange?.({ conversation: active.id, root })} onShowLatest={() => { if (conversation.viewingHistory) void conversation.jumpToLatest() }} />
      ) : active ? (
        <>
          {conversation.viewingHistory && <div className="history-navigation" role="status"><span>Viewing earlier messages</span><button type="button" disabled={conversation.jumpLoading} onClick={() => void conversation.jumpToLatest()}>Jump to latest</button></div>}
          <MessageList
            user={user} title={active.title} messages={conversation.activeMessages} loading={conversation.loading}
            conversationId={active.id} readPositionAtOpen={conversation.openedReadCursors?.[user.id] ?? null}
            voiceHistory={conversation.viewingHistory ? NO_CALLS : voiceHistory} highlightMessageId={highlightMessageId}
            hasMoreCalls={!conversation.viewingHistory && hasMoreCalls}
            loadingOlderCalls={loadingOlderCalls}
            onLoadOlderCalls={onLoadOlderCalls}
            olderCursor={conversation.olderCursor} loadingOlder={conversation.loadingOlder} onLoadOlder={conversation.loadOlder}
            profiles={conversation.profiles} reactions={conversation.reactions} pendingReactions={conversation.pendingReactions}
            readCursors={conversation.readCursors} deliveryCursors={conversation.deliveryCursors} typingUserId={typingUserId}
            communityId={active.communityId}
            threadUnread={conversation.threadUnread}
            onThread={active.threadCapable ? (message) => onThreadChange?.({ conversation: active.id, root: message.thread_root_id ?? message.id }) : undefined}
            onPin={(message) => void pins.toggle(message)} pinnedIds={pins.ids}
            onToggleReaction={(message, emoji) => void conversation.toggleReaction(message, emoji)}
            onReply={conversation.setReplyTo} onEdit={(message) => void conversation.edit(message)} onDelete={(message) => void conversation.remove(message)}
            onMarkUnread={(message) => void conversation.markUnreadFrom(message).then((done) => { if (done) onMarkedUnread?.() })}
          />
          <MessageComposer
            key={`${user.id}:${active.id}`} userId={user.id} conversationId={active.id}
            placeholder={active.placeholder} readOnly={active.readOnly} members={conversation.members.filter((member) => member.id !== user.id)}
            replyTo={conversation.replyTo} replyAuthor={conversation.replyTo ? (conversation.replyTo.sender_id ? conversation.profiles[conversation.replyTo.sender_id]?.username : conversation.replyTo.webhook_name) ?? 'member' : ''}
            onCancelReply={() => conversation.setReplyTo(null)} onSend={conversation.send} onTyping={onTyping}
          />
        </>
      ) : (
        <div className="welcome-panel">
          <span className="welcome-mark">R</span>
          <p className="eyebrow">A GOOD PLACE TO BEGIN</p>
          <h2>Your conversations,<br />all in one place.</h2>
          <p>Choose a conversation from the left, or start a new one to say hello.</p>
          <button className="primary-button compact" onClick={onStart}>Start a conversation <span>↗</span></button>
        </div>
      )}
      <footer className="chat-footer"><span>RUSTCHAT</span><span>Messages are private to their members</span></footer>
      {active && openedThread && <ThreadPanel key={`${active.id}:${openedThread.root}`} user={user} conversationId={active.id} rootId={openedThread.root} readOnly={active.readOnly} communityId={active.communityId} forumChannelId={active.forumChannelId} conversation={conversation} onClose={() => onThreadChange?.(null)} onPin={(message) => void pins.toggle(message)} pinnedIds={pins.ids} jump={openedThread.jump} />}
      {active && showPins && <PinnedMessages messages={pins.messages} profiles={conversation.profiles} onClose={closePins} onOpen={(message) => { closePins(); onOpenPinned?.(message) }} />}
      {active && filesOpenFor === active.id && <SharedFiles key={active.id} conversationId={active.id} onClose={closeFiles} onOpen={(message) => { closeFiles(); onOpenPinned?.(message) }} />}
    </section>
  )
}
