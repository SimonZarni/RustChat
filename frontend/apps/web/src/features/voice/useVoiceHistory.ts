import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '../../lib/api'

export type VoiceCallOutcome = {
  recipients: number
  accepted: { user_id: string; username: string }[]
  declined: number
  no_answer: number
}
export type VoiceHistoryItem = {
  id: string
  caller_id: string
  caller_username: string
  status: 'calling' | 'answered' | 'declined' | 'missed' | 'unanswered'
  created_at: string
  connected_at?: string | null
  /** Seconds of connected audio; absent until the server knows the session ended. */
  duration_secs?: number | null
  outcome?: VoiceCallOutcome
}
type Page = { calls: VoiceHistoryItem[]; next_cursor?: string | null }
type State = { key: string; calls: VoiceHistoryItem[]; cursor: string | null; deep: boolean }

const EMPTY: VoiceHistoryItem[] = []
const PAGE_SIZE = 50

/** Newest first, matching the server's (created_at, id) ordering. */
function newestFirst(a: VoiceHistoryItem, b: VoiceHistoryItem) {
  const delta = Date.parse(b.created_at) - Date.parse(a.created_at)
  return delta !== 0 ? delta : b.id.localeCompare(a.id)
}

/**
 * Polls the newest page and merges it over any older pages the user has
 * loaded, so a refresh never discards earlier history or resets paging.
 */
export function useVoiceHistory(userId: string | undefined, conversationId: string | null, enabled: boolean) {
  const [state, setState] = useState<State>({ key: '', calls: [], cursor: null, deep: false })
  const [loadingOlder, setLoadingOlder] = useState(false)
  const key = `${userId ?? ''}:${conversationId ?? ''}`
  const generation = useRef(0)
  const refresh = useCallback(async () => {
    if (!userId || !conversationId || !enabled) return
    const request = ++generation.current
    try {
      const result = await api<Page>(`/api/v1/conversations/${conversationId}/voice-calls?limit=${PAGE_SIZE}`)
      if (request !== generation.current) return
      const fresh = Array.isArray(result.calls) ? result.calls : EMPTY
      setState((current) => {
        const same = current.key === key
        const oldest = fresh[fresh.length - 1]
        const freshIds = new Set(fresh.map((call) => call.id))
        // Keep previously loaded calls that are older than this page.
        const kept = same && current.deep && oldest
          ? current.calls.filter((call) => !freshIds.has(call.id) && newestFirst(call, oldest) > 0)
          : EMPTY
        const calls = kept.length > 0 ? [...fresh, ...kept].sort(newestFirst) : fresh
        const cursor = same && current.deep ? current.cursor : result.next_cursor ?? null
        const deep = same && current.deep
        if (same && current.cursor === cursor && JSON.stringify(current.calls) === JSON.stringify(calls)) return current
        return { key, calls, cursor, deep }
      })
    } catch { /* Retry on the next refresh. */ }
  }, [userId, conversationId, enabled, key])
  const loadOlder = useCallback(async () => {
    if (!userId || !conversationId || !enabled || loadingOlder || state.key !== key || !state.cursor) return
    setLoadingOlder(true)
    try {
      const result = await api<Page>(`/api/v1/conversations/${conversationId}/voice-calls?limit=${PAGE_SIZE}&before=${encodeURIComponent(state.cursor)}`)
      const older = Array.isArray(result.calls) ? result.calls : EMPTY
      setState((current) => {
        if (current.key !== key) return current
        const known = new Set(current.calls.map((call) => call.id))
        return { key, calls: [...current.calls, ...older.filter((call) => !known.has(call.id))].sort(newestFirst), cursor: result.next_cursor ?? null, deep: true }
      })
    } catch { /* The button stays available to retry. */ }
    finally { setLoadingOlder(false) }
  }, [userId, conversationId, enabled, loadingOlder, state.key, state.cursor, key])
  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => void refresh(), 5000)
    return () => { generation.current += 1; window.clearInterval(timer) }
  }, [refresh])
  const current = state.key === key && enabled
  return { calls: current ? state.calls : EMPTY, hasMore: current && state.cursor !== null, loadingOlder, loadOlder, refresh }
}
