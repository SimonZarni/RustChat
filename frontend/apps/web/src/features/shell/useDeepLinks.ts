import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { useCommunities } from '../communities/useCommunities'
import type { Notification, useNotifications } from '../notifications/useNotifications'
import type { useVoiceCalls, VoiceInvitation } from '../voice/useVoiceCalls'
import type { ConversationListState } from './useConversationList'
import type { Dialogs } from './useDialogs'
import type { OpenNotified } from './useOpenNotified'

type BrowserClick = (item: Notification | undefined) => void

/**
 * A stable click handler for browser notifications. It is needed before the code that
 * can act on a click exists, so that code fills in `ref` later.
 */
export function useBrowserClick() {
  const ref = useRef<BrowserClick>(() => {})
  const onClick = useCallback<BrowserClick>((item) => ref.current(item), [])
  return { ref, onClick }
}

function removeFromAddress(...parameters: string[]) {
  const url = new URL(window.location.href)
  for (const parameter of parameters) url.searchParams.delete(parameter)
  window.history.replaceState(window.history.state, '', url.pathname + url.search + url.hash)
}

type Params = {
  userId: string | undefined
  list: ConversationListState
  dialogs: Dialogs
  communities: ReturnType<typeof useCommunities>
  notifications: ReturnType<typeof useNotifications>
  voiceCalls: ReturnType<typeof useVoiceCalls>
  openNotified: OpenNotified
  browserClick: ReturnType<typeof useBrowserClick>
  onError: (message: string) => void
}

/** Opens a call when the app was started from its push notification. */
function useCallLink({ userId, voiceCalls, openNotified, onError }: Params) {
  const [pendingCallPush, setPendingCallPush] = useState(() => new URLSearchParams(window.location.search).get('voice_call'))
  const refreshCalls = voiceCalls.refresh

  useEffect(() => {
    if (!pendingCallPush || !userId) return
    let alive = true
    void api<{ calls: VoiceInvitation[] }>('/api/v1/voice-calls').then(async ({ calls }) => {
      if (!alive) return
      const call = Array.isArray(calls) ? calls.find((item) => item.id === pendingCallPush) : undefined
      if (call) {
        await openNotified(call.conversation_id, null)
        if (!alive) return
        if (call.response === 'missed') onError('This call has ended or was missed.')
        void refreshCalls()
      } else onError('This call is no longer available.')
      removeFromAddress('voice_call')
      setPendingCallPush(null)
    }).catch((cause: unknown) => { if (alive) onError(errorMessage(cause, 'Could not open the call')) })
    return () => { alive = false }
  }, [pendingCallPush, userId, openNotified, refreshCalls, onError])
}

/** Acts on notification clicks, including the one that may have started the app. */
export function useDeepLinks(params: Params) {
  const { userId, list, dialogs, communities, notifications, openNotified, browserClick, onError } = params
  const [pendingPush, setPendingPush] = useState(() => {
    const query = new URLSearchParams(window.location.search)
    const messageId = query.get('message_notification')
    return messageId || query.get('notifications') === '1' ? { messageId } : null
  })
  useCallLink(params)

  const { showList } = list
  const { setShowNotifications, setShowPeople } = dialogs
  const { markRead, items, loadedForUser } = notifications
  const { setSelectedCommunityId } = communities
  const clickRef = browserClick.ref

  useEffect(() => {
    clickRef.current = (item) => {
      if (!item) { setShowNotifications(true); return }
      void markRead(item.id).catch((cause: unknown) => onError(errorMessage(cause, 'Could not update notification')))
      if (item.conversation_id) void openNotified(item.conversation_id, item.community_id)
      else if (item.community_id) { setSelectedCommunityId(item.community_id); showList() }
      else setShowPeople(true)
    }
    return () => { clickRef.current = () => {} }
  }, [markRead, openNotified, setSelectedCommunityId, showList, setShowNotifications, setShowPeople, onError, clickRef])

  useEffect(() => {
    if (!pendingPush || !userId || loadedForUser !== userId) return
    const item = pendingPush.messageId ? items.find((candidate) => candidate.message_id === pendingPush.messageId) : undefined
    removeFromAddress('message_notification', 'notifications')
    setPendingPush(null)
    clickRef.current(item)
  }, [pendingPush, userId, items, loadedForUser, clickRef])
}
