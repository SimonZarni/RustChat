import { useCallback, useMemo, useRef, useState } from 'react'
import { DialogProvider } from './components/Dialogs'
import { useProfile } from './features/account/useProfile'
import { AuthScreen } from './features/auth/AuthScreen'
import { VerifyEmailScreen } from './features/auth/VerifyEmailScreen'
import { useCommunities } from './features/communities/useCommunities'
import { ChatPanel } from './features/messages/ChatPanel'
import { useConversation } from './features/messages/useConversation'
import { useNotifications } from './features/notifications/useNotifications'
import { useRealtime } from './features/realtime/useRealtime'
import { activeView } from './features/shell/activeView'
import { useCalls } from './features/shell/useCalls'
import { useConversationList, useConversationPolling } from './features/shell/useConversationList'
import { useBrowserClick, useDeepLinks } from './features/shell/useDeepLinks'
import { useDialogs, useShortcuts } from './features/shell/useDialogs'
import { useMessageJump } from './features/shell/useMessageJump'
import { useOpenNotified } from './features/shell/useOpenNotified'
import { useSession, type Session } from './features/shell/useSession'
import { WorkspaceDialogs } from './features/shell/WorkspaceDialogs'
import { WorkspaceSidebar } from './features/shell/WorkspaceSidebar'
import { useVoiceCalls } from './features/voice/useVoiceCalls'
import { useVoiceHistory } from './features/voice/useVoiceHistory'
import { api, errorMessage } from './lib/api'
import { useTheme } from './lib/useTheme'

export default function App() {
  return <DialogProvider><Shell /></DialogProvider>
}

/** Application shell: shows the sign-in screens until there is a user, then the workspace. */
function Shell() {
  const session = useSession()
  const workspace = useWorkspace(session)
  const { user, verifyEmailToken, setVerifyEmailToken } = session

  if (verifyEmailToken !== null) {
    return <VerifyEmailScreen token={verifyEmailToken} onContinue={() => { window.history.replaceState({}, '', '/'); setVerifyEmailToken(null) }} />
  }
  if (session.checkingSession) return <main className="loading-screen"><span className="brand-mark">R</span><p>Opening RustChat…</p></main>
  if (!user) return <AuthScreen onAuthenticated={session.setUser} initialNotice={session.signedOutNotice} />

  return <Workspace {...workspace} user={user} />
}

/** Connects the feature modules. It runs even while signed out, so state survives the sign-in screens. */
function useWorkspace(session: Session) {
  const [theme, setTheme] = useTheme()
  const [error, setError] = useState('')
  const dialogs = useDialogs()
  const socketRef = useRef<WebSocket | null>(null)
  const browserClick = useBrowserClick()
  const { user } = session
  const userId = user?.id

  const communities = useCommunities(user, setError)
  const userProfile = useProfile(user, setError)
  const notifications = useNotifications(user, setError, browserClick.onClick)
  const voiceCalls = useVoiceCalls(user, setError)
  const list = useConversationList(userId)
  const { activeId, conversations, scheduleConversationRefresh, refreshConversations, receivedActivityRef } = list

  const { refresh: reloadNotifications } = notifications
  const refreshNotifications = useCallback(() => { void reloadNotifications().catch(() => {}) }, [reloadNotifications])
  const handleMessagesRead = useCallback(() => { refreshNotifications(); scheduleConversationRefresh() }, [refreshNotifications, scheduleConversationRefresh])
  const conversation = useConversation(activeId, socketRef, setError, handleMessagesRead)
  const voiceHistory = useVoiceHistory(userId, activeId, conversations.some((item) => item.id === activeId))
  const handleNotification = useCallback(() => {
    window.dispatchEvent(new Event('rustchat:thread-inbox-updated'))
    receivedActivityRef.current = true
    refreshNotifications()
    void refreshConversations().catch((cause: unknown) => setError(errorMessage(cause, 'Could not refresh conversations')))
  }, [refreshNotifications, refreshConversations, receivedActivityRef])
  const { refresh: reloadCalls } = voiceCalls
  const { refresh: reloadCallHistory } = voiceHistory
  const handleVoiceCall = useCallback(() => { void reloadCalls(); void reloadCallHistory() }, [reloadCalls, reloadCallHistory])
  const presenceConversationIds = useMemo(() => conversations.filter((item) => item.kind === 'direct').map((item) => item.id), [conversations])
  const realtime = useRealtime({ user, activeId, socketRef, conversation, communities, onNotification: handleNotification, onConversationActivity: scheduleConversationRefresh, onVoiceCall: handleVoiceCall, presenceConversationIds })

  const openNotified = useOpenNotified(list, communities, setError)
  const jump = useMessageJump(activeId, conversation, openNotified)
  const calls = useCalls(voiceCalls, openNotified, setError)
  useDeepLinks({ userId, list, dialogs, communities, notifications, voiceCalls, openNotified, browserClick, onError: setError })
  useConversationPolling(list, userId, setError)
  useShortcuts(dialogs)

  function endSession(notice: string) {
    list.reset()
    calls.reset()
    session.setUser(null); setError(''); session.setSignedOutNotice(notice); dialogs.setShowSettings(false)
    conversation.reset()
    communities.reset()
    notifications.reset()
  }

  async function signOut() {
    await calls.cancelBeforeSignOut()
    try { await api('/api/v1/auth/logout', { method: 'POST' }) } catch { /* Clear local state even if the session expired. */ }
    endSession('')
  }

  return {
    theme, setTheme, error, setError, dialogs, communities, userProfile, notifications, voiceCalls, list, conversation, voiceHistory,
    realtime, openNotified, jump, calls, endSession, signOut, setUser: session.setUser,
  }
}

function Workspace(props: ReturnType<typeof useWorkspace> & { user: NonNullable<Session['user']> }) {
  const { user, error, setError, dialogs, communities, userProfile, list, conversation, voiceHistory, realtime, jump, calls } = props
  const active = activeView({
    activeId: list.activeId, userId: user.id, conversations: list.conversations, channels: communities.channels,
    communities: communities.communities, selectedCommunityId: communities.selectedCommunityId, profiles: conversation.profiles,
  })

  return (
    <main className="workspace">
      <WorkspaceSidebar
        user={user} profile={userProfile.profile} list={list} dialogs={dialogs} calls={calls} voiceCalls={props.voiceCalls}
        communities={communities} notifications={props.notifications} conversation={conversation} presence={realtime.presence}
        onSignOut={() => void props.signOut()} onError={setError}
      />
      <ChatPanel
        user={user} active={active} hiddenOnMobile={list.mobileList} inert={dialogs.showSettings} connected={realtime.connected} error={error}
        highlightMessageId={jump.highlightId} thread={jump.openThread} onThreadChange={jump.setOpenThread} voiceHistory={voiceHistory.calls} hasMoreCalls={voiceHistory.hasMore} loadingOlderCalls={voiceHistory.loadingOlder} onLoadOlderCalls={() => void voiceHistory.loadOlder()}
        onOpenPinned={jump.openPinned}
        onDismissError={() => setError('')} onBack={() => list.setMobileList(true)} onMarkedUnread={list.showList} onStart={() => dialogs.setShowNewConversation(true)}
        onStartVoice={() => void calls.startVoiceCall(active)}
        startingVoice={calls.startingCall}
        conversation={conversation} typingUserId={realtime.typingUserId} onTyping={realtime.sendTyping}
      />
      <WorkspaceDialogs
        user={user} userProfile={userProfile} list={list} dialogs={dialogs} calls={calls} jump={jump} communities={communities}
        notifications={props.notifications} voiceCalls={props.voiceCalls} conversation={conversation} openNotified={props.openNotified}
        theme={props.theme} onThemeChange={props.setTheme} onUserChange={props.setUser} onAccountClosed={props.endSession} onError={setError}
      />
    </main>
  )
}
