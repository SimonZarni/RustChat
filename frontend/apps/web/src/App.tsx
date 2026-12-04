import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { DialogProvider } from './components/Dialogs'
import { AccountFooter } from './features/account/AccountFooter'
import { AuthScreen } from './features/auth/AuthScreen'
import { VerifyEmailScreen } from './features/auth/VerifyEmailScreen'
import { CommunitySection } from './features/communities/CommunitySection'
import { useCommunities } from './features/communities/useCommunities'
import { ConversationList } from './features/conversations/ConversationList'
import { NewConversationDialog } from './features/conversations/NewConversationDialog'
import { PeopleDialog } from './features/social/PeopleDialog'
import { NotificationDialog } from './features/notifications/NotificationDialog'
import { useNotifications } from './features/notifications/useNotifications'
import { SettingsPage } from './features/settings/SettingsPage'
import { SearchDialog } from './features/search/SearchDialog'
import type { SearchHit } from './features/search/useMessageSearch'
import { useProfile } from './features/account/useProfile'
import { ChatPanel } from './features/messages/ChatPanel'
import { ThreadsInbox } from './features/messages/ThreadsInbox'
import { useConversation } from './features/messages/useConversation'
import { useRealtime } from './features/realtime/useRealtime'
import { api, errorMessage } from './lib/api'
import { conversationShortcut, displayName, searchShortcut } from './lib/format'
import { readVerifyEmailToken } from './lib/links'
import { useTheme } from './lib/useTheme'
import type { Category, Channel, Conversation, User } from './types'
import type { VoiceTarget } from './features/voice/VoiceRoomDialog'
import { useVoiceCalls } from './features/voice/useVoiceCalls'
import { useVoiceHistory } from './features/voice/useVoiceHistory'
import { IncomingCallDialog } from './features/voice/IncomingCallDialog'
import type { Notification as InboxNotification } from './features/notifications/useNotifications'
const VoiceRoomDialog = lazy(() => import('./features/voice/VoiceRoomDialog').then((module) => ({ default: module.VoiceRoomDialog })))

/** Quiet period that merges bursts of reads and messages into one list refresh. */
const CONVERSATION_REFRESH_DELAY_MS = 800
/** Fallback for activity that has no realtime signal, such as group messages in conversations that are not open. */
const CONVERSATION_POLL_MS = 30_000
/** Pages of 50 messages searched back through when opening a search result. */
const MAX_JUMP_PAGES = 20
const HIGHLIGHT_MS = 3000

export default function App() {
  return <DialogProvider><Shell /></DialogProvider>
}

/** Application shell: session lifecycle and the layout that wires the feature modules together. */
function Shell() {
  const [theme, setTheme] = useTheme()
  const [user, setUser] = useState<User | null>(null)
  const [checkingSession, setCheckingSession] = useState(true)
  const [signedOutNotice, setSignedOutNotice] = useState('')
  const [error, setError] = useState('')
  const [verifyEmailToken, setVerifyEmailToken] = useState(readVerifyEmailToken)
  const [conversations, setConversations] = useState<Conversation[]>([])
  const [activeId, setActiveId] = useState<string | null>(null)
  const [showNewConversation, setShowNewConversation] = useState(false)
  const [showPeople, setShowPeople] = useState(false)
  const [showNotifications, setShowNotifications] = useState(false)
  const [showSettings, setShowSettings] = useState(false)
  const [showSearch, setShowSearch] = useState(false)
  const [showThreads, setShowThreads] = useState(false)
  // A search result being opened: wait for its conversation, load history until the message is there, then highlight it.
  const [pendingJump, setPendingJump] = useState<{ conversationId: string; messageId: string; pages: number } | null>(null)
  const [highlightId, setHighlightId] = useState<string | null>(null)
  const [openThread, setOpenThread] = useState<{ conversation: string; root: string; jump?: { id: string; sequence: number } } | null>(null)
  const settingsButtonRef = useRef<HTMLButtonElement | null>(null)
  const settingsWasOpen = useRef(false)
  // Return focus to the Settings button once the page has closed and the sidebar is interactive again.
  useEffect(() => {
    if (settingsWasOpen.current && !showSettings) settingsButtonRef.current?.focus()
    settingsWasOpen.current = showSettings
  }, [showSettings])
  const [pendingPush, setPendingPush] = useState(() => {
    const query = new URLSearchParams(window.location.search)
    const messageId = query.get('message_notification')
    return messageId || query.get('notifications') === '1' ? { messageId } : null
  })
  const [pendingCallPush, setPendingCallPush] = useState(() => new URLSearchParams(window.location.search).get('voice_call'))
  const [voiceTarget, setVoiceTarget] = useState<VoiceTarget | null>(null)
  const [startingCall, setStartingCall] = useState(false)
  const [mobileList, setMobileList] = useState(true)
  const socketRef = useRef<WebSocket | null>(null)
  const conversationRequestRef = useRef(0)
  const navigationRequestRef = useRef(0)
  const callSessionRef = useRef(0)
  const startingCallRef = useRef(false)
  const receivedActivityRef = useRef(false)
  const refreshTimerRef = useRef(0)
  const browserClickRef = useRef<(item: InboxNotification | undefined) => void>(() => {})
  const onBrowserClick = useCallback((item: InboxNotification | undefined) => browserClickRef.current(item), [])

  const communities = useCommunities(user, setError)
  const { profile, setProfile } = useProfile(user, setError)
  const notifications = useNotifications(user, setError, onBrowserClick)
  const voiceCalls = useVoiceCalls(user, setError)
  const refreshNotifications = useCallback(() => { void notifications.refresh().catch(() => {}) }, [notifications.refresh])
  const userId = user?.id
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
  const handleMessagesRead = useCallback(() => { refreshNotifications(); scheduleConversationRefresh() }, [refreshNotifications, scheduleConversationRefresh])
  const conversation = useConversation(activeId, socketRef, setError, handleMessagesRead)
  const voiceHistory = useVoiceHistory(userId, activeId, conversations.some((item) => item.id === activeId))
  const handleNotification = useCallback(() => {
    window.dispatchEvent(new Event('rustchat:thread-inbox-updated'))
    receivedActivityRef.current = true
    refreshNotifications()
    void refreshConversations().catch((cause: unknown) => setError(errorMessage(cause, 'Could not refresh conversations')))
  }, [refreshNotifications, refreshConversations])
  const handleVoiceCall = useCallback(() => { void voiceCalls.refresh(); void voiceHistory.refresh() }, [voiceCalls.refresh, voiceHistory.refresh])
  const presenceConversationIds = useMemo(() => conversations.filter((item) => item.kind === 'direct').map((item) => item.id), [conversations])
  const realtime = useRealtime({ user, activeId, socketRef, conversation, communities, onNotification: handleNotification, onConversationActivity: scheduleConversationRefresh, onVoiceCall: handleVoiceCall, presenceConversationIds })

  const notificationTargets = useMemo(() => [
    ...conversations.map((item) => ({ id: item.id, label: item.kind === 'direct' ? item.members.filter((memberId) => memberId !== user?.id).map((memberId) => conversation.profiles[memberId]?.username).find(Boolean) ?? 'Direct message' : item.name ?? 'Group conversation' })),
  ], [conversations, user?.id, conversation.profiles])
  const notificationCommunities = useMemo(() => communities.communities.map(({ id, name }) => ({ id, name })), [communities.communities])
  const notificationNames = useMemo(() => Object.fromEntries(notifications.items.filter((item) => item.actor_id && item.actor_username).reverse().map((item) => [item.actor_id!, item.actor_username!])), [notifications.items])

  const openConversation = useCallback((conversationId: string) => {
    navigationRequestRef.current += 1
    setActiveId(conversationId)
    setMobileList(false)
  }, [])

  const openNotifiedConversation = useCallback(async (conversationId: string, communityId: string | null) => {
    const request = ++navigationRequestRef.current
    // Discard any older list request so it cannot overwrite the newly loaded conversation.
    conversationRequestRef.current += 1
    try {
      if (communityId) {
        const [channels, categories] = await Promise.all([
          api<{ channels: Channel[] }>(`/api/v1/communities/${communityId}/channels`),
          api<{ categories: Category[] }>(`/api/v1/communities/${communityId}/categories`),
        ])
        if (request !== navigationRequestRef.current) return
        if (!channels.channels.some((channel) => channel.conversation_id === conversationId)) throw new Error('This channel is no longer available.')
        communities.setSelectedCommunityId(communityId)
        communities.setChannels(channels.channels)
        communities.setCategories(categories.categories)
        setError('')
        openConversation(conversationId)
        return
      }
      const result = await api<{ conversation: Conversation }>(`/api/v1/conversations/${conversationId}`)
      if (request !== navigationRequestRef.current) return
      conversationRequestRef.current += 1
      setConversations((current) => [result.conversation, ...current.filter((item) => item.id !== result.conversation.id)])
      setError('')
      openConversation(conversationId)
    } catch (cause) {
      if (request === navigationRequestRef.current) setError(errorMessage(cause, 'Could not open conversation'))
    }
  }, [communities.setSelectedCommunityId, communities.setChannels, communities.setCategories, openConversation])

  const loadOlderMessages = conversation.loadOlder
  function openSearchHit(hit: SearchHit) {
    setShowSearch(false)
    setHighlightId(null)
    if (hit.thread_root_id) {
      // A thread reply is not in the channel timeline: open its thread instead.
      setPendingJump(null)
      setOpenThread({ conversation: hit.conversation_id, root: hit.thread_root_id })
    } else {
      const pending = { conversationId: hit.conversation_id, messageId: hit.message_id, pages: 0 }
      if (conversation.viewingHistory && hit.conversation_id === activeId) {
        void conversation.jumpToLatest().then((loaded) => { if (loaded) setPendingJump(pending) })
      } else setPendingJump(pending)
    }
    void openNotifiedConversation(hit.conversation_id, hit.channel?.community_id ?? null)
  }

  // Finish opening a search result: once its conversation has loaded, page back through history until the message is
  // present (bounded), then highlight it. A message that was deleted since the search is reported instead of waited for.
  useEffect(() => {
    if (!pendingJump || activeId !== pendingJump.conversationId || conversation.loading || conversation.loadingOlder) return
    if (conversation.activeMessages.some((message) => message.id === pendingJump.messageId)) {
      setHighlightId(pendingJump.messageId)
      setPendingJump(null)
    } else if (conversation.olderCursor !== null && pendingJump.pages < MAX_JUMP_PAGES) {
      setPendingJump({ ...pendingJump, pages: pendingJump.pages + 1 })
      void loadOlderMessages()
    } else {
      setError('Could not find that message in the conversation. It may have been deleted.')
      setPendingJump(null)
    }
  }, [pendingJump, activeId, conversation.loading, conversation.loadingOlder, conversation.activeMessages, conversation.olderCursor, loadOlderMessages])
  useEffect(() => {
    if (!highlightId) return
    const timer = window.setTimeout(() => setHighlightId(null), HIGHLIGHT_MS)
    return () => window.clearTimeout(timer)
  }, [highlightId])

  useEffect(() => {
    if (!pendingCallPush || !userId) return
    let alive = true
    void api<{ calls: import('./features/voice/useVoiceCalls').VoiceInvitation[] }>('/api/v1/voice-calls').then(async ({ calls }) => {
      if (!alive) return
      const call = Array.isArray(calls) ? calls.find((item) => item.id === pendingCallPush) : undefined
      if (call) {
        await openNotifiedConversation(call.conversation_id, null)
        if (!alive) return
        if (call.response === 'missed') setError('This call has ended or was missed.')
        void voiceCalls.refresh()
      } else setError('This call is no longer available.')
      const url = new URL(window.location.href)
      url.searchParams.delete('voice_call')
      window.history.replaceState(window.history.state, '', url.pathname + url.search + url.hash)
      setPendingCallPush(null)
    }).catch((cause: unknown) => { if (alive) setError(errorMessage(cause, 'Could not open the call')) })
    return () => { alive = false }
  }, [pendingCallPush, userId, openNotifiedConversation, voiceCalls.refresh])

  useEffect(() => {
    browserClickRef.current = (item) => {
      if (!item) { setShowNotifications(true); return }
      void notifications.markRead(item.id).catch((cause: unknown) => setError(errorMessage(cause, 'Could not update notification')))
      if (item.conversation_id) void openNotifiedConversation(item.conversation_id, item.community_id)
      else if (item.community_id) { navigationRequestRef.current += 1; communities.setSelectedCommunityId(item.community_id); setActiveId(null); setMobileList(true) }
      else setShowPeople(true)
    }
    return () => { browserClickRef.current = () => {} }
  }, [notifications.markRead, openNotifiedConversation, communities.setSelectedCommunityId])

  useEffect(() => {
    if (!pendingPush || !userId || notifications.loadedForUser !== userId) return
    const item = pendingPush.messageId ? notifications.items.find((candidate) => candidate.message_id === pendingPush.messageId) : undefined
    const url = new URL(window.location.href)
    url.searchParams.delete('message_notification')
    url.searchParams.delete('notifications')
    window.history.replaceState(window.history.state, '', url.pathname + url.search + url.hash)
    setPendingPush(null)
    browserClickRef.current(item)
  }, [pendingPush, userId, notifications.items, notifications.loadedForUser])

  useEffect(() => {
    let alive = true
    api<{ user: User }>('/api/v1/auth/me')
      .then(({ user: current }) => { if (alive) setUser(current) })
      .catch(() => {})
      .finally(() => { if (alive) setCheckingSession(false) })
    return () => { alive = false }
  }, [])

  useEffect(() => {
    if (!userId) return
    void refreshConversations(true).catch((cause: unknown) => setError(errorMessage(cause, 'Could not load conversations')))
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
  }, [userId, refreshConversations])

  // Ctrl/⌘ + K opens the new-conversation dialog unless the user is typing; Ctrl/⌘ + Shift + F opens search.
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      const target = event.target
      const typing = target instanceof HTMLElement && (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))
      if (!typing && (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        setShowNewConversation(true)
      }
      // Ctrl/⌘ + Shift + F opens message search, including from inside the composer.
      if ((event.metaKey || event.ctrlKey) && event.shiftKey && event.key.toLowerCase() === 'f') {
        event.preventDefault()
        setShowSearch(true)
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [])

  function endSession(notice: string) {
    conversationRequestRef.current += 1; navigationRequestRef.current += 1
    callSessionRef.current += 1
    receivedActivityRef.current = false
    const callId = voiceTarget?.callId
    setVoiceTarget(null)
    if (callId) void api(`/api/v1/voice-calls/${callId}`, { method: 'DELETE' }).catch(() => {})
    setUser(null); setError(''); setSignedOutNotice(notice); setShowSettings(false)
    setConversations([]); setActiveId(null)
    conversation.reset()
    communities.reset()
    notifications.reset()
  }

  async function signOut() {
    if (voiceTarget?.callId) {
      try { await api(`/api/v1/voice-calls/${voiceTarget.callId}`, { method: 'DELETE' }) } catch { /* The invitation may already have ended. */ }
    }
    try { await api('/api/v1/auth/logout', { method: 'POST' }) } catch { /* Clear local state even if the session expired. */ }
    endSession('')
  }

  if (verifyEmailToken !== null) {
    return <VerifyEmailScreen token={verifyEmailToken} onContinue={() => { window.history.replaceState({}, '', '/'); setVerifyEmailToken(null) }} />
  }
  if (checkingSession) return <main className="loading-screen"><span className="brand-mark">R</span><p>Opening RustChat…</p></main>
  if (!user) return <AuthScreen onAuthenticated={setUser} initialNotice={signedOutNotice} />

  const activeConversation = conversations.find((item) => item.id === activeId)
  const activeChannel = communities.channels.find((channel) => channel.conversation_id === activeId)
  const selectedCommunity = communities.communities.find((item) => item.id === communities.selectedCommunityId)
  const selectedChannelCount = communities.channels.filter((channel) => channel.community_id === communities.selectedCommunityId).length
  const directPeerName = activeConversation?.kind === 'direct'
    ? activeConversation.members.filter((memberId) => memberId !== user.id).map((memberId) => conversation.profiles[memberId]?.username).find(Boolean)
    : undefined
  const title = activeChannel?.name ?? (activeConversation ? directPeerName ?? displayName(activeConversation, user.id) : 'Your messages')
  const active = activeId && (activeConversation || activeChannel) ? {
    id: activeId,
    title,
    subtitle: activeConversation?.kind === 'group'
      ? `${activeConversation.members.length} members`
      : activeChannel ? `${selectedChannelCount} channels · ${selectedCommunity?.name ?? 'Community'}` : 'Private conversation',
    avatar: activeChannel ? '#' : activeConversation?.kind === 'group' ? 'G' : 'D',
    placeholder: activeChannel ? `Message #${activeChannel.name}` : `Message ${title}`,
    readOnly: activeChannel?.read_only ?? false,
    voiceCapable: Boolean(activeConversation && !activeChannel),
    communityId: activeChannel?.community_id,
    threadCapable: activeChannel ? activeChannel.channel_type !== 'voice' : Boolean(activeConversation),
  } : null
  const incomingCall = !voiceTarget && !startingCall ? voiceCalls.calls.find((call) => call.response === 'pending') : undefined
  const busyCalls = voiceTarget ? voiceCalls.calls.filter((call) => call.response === 'pending') : []
  const missedCalls = voiceCalls.calls.filter((call) => call.response === 'missed')

  async function startVoiceCall() {
    if (!active || startingCallRef.current || voiceTarget) return
    startingCallRef.current = true
    const session = callSessionRef.current
    setStartingCall(true)
    try {
      const result = await api<{ id: string }>(`/api/v1/conversations/${active.id}/voice-calls`, { method: 'POST' })
      if (session !== callSessionRef.current) { void api(`/api/v1/voice-calls/${result.id}`, { method: 'DELETE' }).catch(() => {}); return }
      setVoiceTarget({ title: active.title, tokenPath: `/api/v1/conversations/${active.id}/voice-token`, autoJoin: true, callId: result.id })
    } catch (cause) { setError(errorMessage(cause, 'Could not start call')) }
    finally { startingCallRef.current = false; setStartingCall(false) }
  }

  function closeVoice() {
    const callId = voiceTarget?.callId
    setVoiceTarget(null)
    if (callId) void api(`/api/v1/voice-calls/${callId}`, { method: 'DELETE' }).catch(() => {})
  }

  return (
    <main className="workspace">
      <aside className="workspace-rail" inert={showSettings}>
        <div className="rail-brand" aria-label="RustChat">R</div>
        <div className="rail-divider" />
        <div className="rail-avatar" title={user.username}>{user.username.slice(0, 1).toUpperCase()}</div>
        <div className="rail-spacer" />
        <button className="rail-account" onClick={() => void signOut()} aria-label={`Sign out ${user.username}`} title="Sign out">↗</button>
      </aside>
      <aside className={`conversation-sidebar ${mobileList ? 'mobile-visible' : ''}`} inert={showSettings}>
        <header className="sidebar-header">
          <div><p className="eyebrow">YOUR WORKSPACE</p><h1>Messages</h1></div>
          <div className="sidebar-actions">
            <button className="new-button bell-button" aria-label={notifications.unreadCount ? `Notifications, ${notifications.unreadCount} unread` : 'Notifications'} title="Notifications" onClick={() => setShowNotifications(true)}>
              <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M6 8a6 6 0 1 1 12 0c0 7 3 8 3 8H3s3-1 3-8" /><path d="M10.3 21a1.9 1.9 0 0 0 3.4 0" /></svg>
              {notifications.unreadCount > 0 && <span className="bell-badge" aria-hidden="true">{notifications.unreadCount > 99 ? '99+' : notifications.unreadCount}</span>}
            </button>
            <button className="new-button" onClick={() => setShowNewConversation(true)} aria-label="New conversation" title={`New conversation (${conversationShortcut})`}>+</button>
          </div>
        </header>
        <button type="button" className="sidebar-search" onClick={() => setShowThreads(true)}><span aria-hidden="true">#</span><span>Threads</span></button>
        <button type="button" className="sidebar-search" onClick={() => setShowSearch(true)} title={`Search messages (${searchShortcut})`}><span aria-hidden="true">⌕</span><span>Search messages</span><kbd aria-hidden="true">{searchShortcut}</kbd></button>
        <button className="people-entry" onClick={() => setShowPeople(true)}><span aria-hidden="true">◎</span> Friends &amp; blocked</button>
        {missedCalls.map((call) => <div className="notification-entry" key={call.id} role="status"><span>Missed call from {call.caller_username}</span><button type="button" onClick={() => void voiceCalls.respond(call, 'dismissed')}>Dismiss</button></div>)}
        <CommunitySection
          state={communities} user={user} activeId={activeId} onOpenConversation={openConversation}
          onClearActive={() => { navigationRequestRef.current += 1; setActiveId(null) }} onChannelDeleted={(id) => setActiveId((current) => current === id ? null : current)} onJoinVoice={(channel) => setVoiceTarget({ title: channel.name, tokenPath: `/api/v1/channels/${channel.id}/voice-token` })} onError={setError}
        />
        <div className="section-heading dm-heading">
          <span>DIRECT MESSAGES</span>
          <button onClick={() => setShowNewConversation(true)} aria-label="New direct message">+</button>
        </div>
        <ConversationList
          conversations={conversations} activeId={activeId} userId={user.id} profiles={conversation.profiles} notificationNames={notificationNames} presence={realtime.presence}
          onSelect={(id) => { openConversation(id); setError('') }} onStart={() => setShowNewConversation(true)}
        />
        <AccountFooter ref={settingsButtonRef} user={user} profile={profile} onOpenSettings={() => setShowSettings(true)} onSignOut={() => void signOut()} />
      </aside>
      <ChatPanel
        user={user} active={active} hiddenOnMobile={mobileList} inert={showSettings} connected={realtime.connected} error={error}
        highlightMessageId={highlightId} thread={openThread} onThreadChange={setOpenThread} voiceHistory={voiceHistory.calls} hasMoreCalls={voiceHistory.hasMore} loadingOlderCalls={voiceHistory.loadingOlder} onLoadOlderCalls={() => void voiceHistory.loadOlder()}
        onOpenPinned={(message) => { setHighlightId(null); setPendingJump(null); if (message.thread_root_id) { setOpenThread({ conversation: message.conversation_id, root: message.thread_root_id, jump: { id: message.id, sequence: message.sequence } }) } else { setOpenThread(null); void conversation.jumpToMessage(message).then((found) => { if (found) setHighlightId(message.id) }) } }}
        onDismissError={() => setError('')} onBack={() => setMobileList(true)} onMarkedUnread={() => { navigationRequestRef.current += 1; setActiveId(null); setMobileList(true) }} onStart={() => setShowNewConversation(true)}
        onStartVoice={() => void startVoiceCall()}
        startingVoice={startingCall}
        conversation={conversation} typingUserId={realtime.typingUserId} onTyping={realtime.sendTyping}
      />
      {showNewConversation && (
        <NewConversationDialog
          onClose={() => setShowNewConversation(false)} onError={setError}
          onCreated={(created) => { setConversations((current) => [created, ...current.filter((item) => item.id !== created.id)]); openConversation(created.id) }}
        />
      )}
      {showThreads && <ThreadsInbox onClose={() => setShowThreads(false)} onOpen={(item) => { setShowThreads(false); setOpenThread({ conversation: item.conversation_id, root: item.root_id }); void openNotifiedConversation(item.conversation_id, item.community_id) }} />}
      {showSearch && <SearchDialog conversations={notificationTargets} activeThreadRoot={openThread?.conversation === activeId ? openThread.root : undefined} onClose={() => setShowSearch(false)} onOpen={openSearchHit} />}
      {showPeople && <PeopleDialog onClose={() => setShowPeople(false)} onError={setError} />}
      {showNotifications && <NotificationDialog
        items={notifications.items} unreadCount={notifications.unreadCount} onClose={() => setShowNotifications(false)}
        onRead={async (id) => { try { await notifications.markRead(id) } catch (cause) { setError(errorMessage(cause, 'Could not update notification')) } }}
        onReadAll={async () => { try { await notifications.markAllRead() } catch (cause) { setError(errorMessage(cause, 'Could not update notifications')) } }}
        onOpenConversation={(id, _kind, communityId, threadRoot) => { setOpenThread(threadRoot ? { conversation: id, root: threadRoot } : null); void openNotifiedConversation(id, communityId) }} onOpenFriends={() => setShowPeople(true)}
        onOpenCommunity={(id) => { navigationRequestRef.current += 1; communities.setSelectedCommunityId(id); setActiveId(null); setMobileList(true) }}
      />}
      {showSettings && <SettingsPage
        user={user} profile={profile} onProfileChange={setProfile} theme={theme} onThemeChange={setTheme} onUserChange={setUser} onAccountClosed={endSession}
        notificationTargets={notificationTargets} notificationCommunities={notificationCommunities}
        onClose={() => setShowSettings(false)} onError={setError}
      />}
      {incomingCall && <IncomingCallDialog key={incomingCall.id} call={incomingCall} onExpire={() => void voiceCalls.refresh()} onAccept={async () => { const session = callSessionRef.current; const conversationId = await voiceCalls.respond(incomingCall, 'accepted'); if (conversationId && session === callSessionRef.current) { void openNotifiedConversation(conversationId, null); setVoiceTarget({ title: incomingCall.caller_username, tokenPath: `/api/v1/conversations/${conversationId}/voice-token`, autoJoin: true }) } }} onDecline={async () => { await voiceCalls.respond(incomingCall, 'declined') }} />}
      {voiceTarget && <Suspense fallback={null}><VoiceRoomDialog target={voiceTarget} onClose={closeVoice} onError={setError} incomingCalls={busyCalls} onDeclineCall={(call) => void voiceCalls.respond(call, 'declined')} /></Suspense>}
    </main>
  )
}
