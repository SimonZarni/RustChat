import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { User } from '../../types'

export type VoiceInvitation = { id: string; conversation_id: string; caller_id: string; caller_username: string; response: 'pending' | 'missed'; created_at: string; expires_at: string }

export function useVoiceCalls(user: User | null, onError: (message: string) => void) {
  const [state, setState] = useState<{ userId: string; calls: VoiceInvitation[] }>({ userId: '', calls: [] })
  const generation = useRef(0)
  const userId = user?.id
  const calls = state.userId === userId ? state.calls : []
  const refresh = useCallback(async () => {
    if (!userId) return
    const request = ++generation.current
    try {
      const result = await api<{ calls: VoiceInvitation[] }>('/api/v1/voice-calls')
      if (request === generation.current) setState({ userId, calls: Array.isArray(result.calls) ? result.calls : [] })
    } catch { /* Retry on the next poll or realtime hint. */ }
  }, [userId])
  useEffect(() => {
    if (!userId) return
    void refresh()
    const timer = window.setInterval(() => void refresh(), 10000)
    return () => { generation.current += 1; window.clearInterval(timer) }
  }, [userId, refresh])
  const respond = useCallback(async (call: VoiceInvitation, response: 'accepted' | 'declined' | 'dismissed') => {
    try {
      const result = await api<{ conversation_id: string }>(`/api/v1/voice-calls/${call.id}/response`, { method: 'POST', body: JSON.stringify({ response }) })
      generation.current += 1
      setState((current) => current.userId === userId ? { ...current, calls: current.calls.filter((item) => item.id !== call.id) } : current)
      return result.conversation_id
    } catch (cause) { onError(errorMessage(cause, 'Could not update the call')); void refresh(); return null }
  }, [onError, refresh, userId])
  return { calls, refresh, respond }
}
