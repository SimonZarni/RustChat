import { useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { VoiceInvitation, useVoiceCalls } from '../voice/useVoiceCalls'
import type { VoiceTarget } from '../voice/VoiceRoomDialog'
import type { OpenNotified } from './useOpenNotified'

function cancelInvitation(callId: string) {
  return api(`/api/v1/voice-calls/${callId}`, { method: 'DELETE' })
}

/** The voice room the user is in, and starting, answering and leaving calls. */
export function useCalls(voiceCalls: ReturnType<typeof useVoiceCalls>, openNotified: OpenNotified, onError: (message: string) => void) {
  const [voiceTarget, setVoiceTarget] = useState<VoiceTarget | null>(null)
  const [startingCall, setStartingCall] = useState(false)
  // Bumped on sign-out so that a call still being set up is abandoned.
  const callSessionRef = useRef(0)
  const startingCallRef = useRef(false)

  async function startVoiceCall(conversation: { id: string; title: string } | null) {
    if (!conversation || startingCallRef.current || voiceTarget) return
    startingCallRef.current = true
    const session = callSessionRef.current
    setStartingCall(true)
    try {
      const result = await api<{ id: string }>(`/api/v1/conversations/${conversation.id}/voice-calls`, { method: 'POST' })
      if (session !== callSessionRef.current) { void cancelInvitation(result.id).catch(() => {}); return }
      setVoiceTarget({ title: conversation.title, tokenPath: `/api/v1/conversations/${conversation.id}/voice-token`, autoJoin: true, callId: result.id })
    } catch (cause) { onError(errorMessage(cause, 'Could not start call')) }
    finally { startingCallRef.current = false; setStartingCall(false) }
  }

  async function accept(call: VoiceInvitation) {
    const session = callSessionRef.current
    const conversationId = await voiceCalls.respond(call, 'accepted')
    if (conversationId && session === callSessionRef.current) {
      void openNotified(conversationId, null)
      setVoiceTarget({ title: call.caller_username, tokenPath: `/api/v1/conversations/${conversationId}/voice-token`, autoJoin: true })
    }
  }

  function closeVoice() {
    const callId = voiceTarget?.callId
    setVoiceTarget(null)
    if (callId) void cancelInvitation(callId).catch(() => {})
  }

  /** Ends any call as part of signing out. */
  function reset() {
    callSessionRef.current += 1
    closeVoice()
  }

  /** Cancels a ringing invitation while the session can still authorise it. */
  async function cancelBeforeSignOut() {
    if (!voiceTarget?.callId) return
    try { await cancelInvitation(voiceTarget.callId) } catch { /* The invitation may already have ended. */ }
  }

  return { voiceTarget, setVoiceTarget, startingCall, startVoiceCall, accept, closeVoice, reset, cancelBeforeSignOut }
}

export type Calls = ReturnType<typeof useCalls>
