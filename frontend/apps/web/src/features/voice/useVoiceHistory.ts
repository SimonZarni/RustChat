import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '../../lib/api'

export type VoiceHistoryItem = { id: string; caller_id: string; caller_username: string; status: 'calling' | 'answered' | 'declined' | 'missed' | 'unanswered'; created_at: string }
const EMPTY: VoiceHistoryItem[] = []

export function useVoiceHistory(userId: string | undefined, conversationId: string | null, enabled: boolean) {
  const [state, setState] = useState<{ key: string; calls: VoiceHistoryItem[] }>({ key: '', calls: [] })
  const key = `${userId ?? ''}:${conversationId ?? ''}`
  const generation = useRef(0)
  const refresh = useCallback(async () => {
    if (!userId || !conversationId || !enabled) return
    const request = ++generation.current
    try {
      const result = await api<{ calls: VoiceHistoryItem[] }>(`/api/v1/conversations/${conversationId}/voice-calls`)
      if (request === generation.current) {
        const calls = Array.isArray(result.calls) ? result.calls : EMPTY
        setState((current) => current.key === key && JSON.stringify(current.calls) === JSON.stringify(calls) ? current : { key, calls })
      }
    } catch { /* Retry on the next refresh. */ }
  }, [userId, conversationId, enabled, key])
  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => void refresh(), 5000)
    return () => { generation.current += 1; window.clearInterval(timer) }
  }, [refresh])
  return { calls: state.key === key && enabled ? state.calls : EMPTY, refresh }
}
