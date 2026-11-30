import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'

export type SearchHit = {
  message_id: string
  conversation_id: string
  conversation_kind: 'direct' | 'group'
  conversation_name: string | null
  channel: { id: string; name: string; community_id: string; community_name: string } | null
  sequence: number
  /** Set when the message is a reply in a thread; open that thread to see it. */
  thread_root_id?: string | null
  /** `null` for a webhook post; `sender_username` is then the webhook's name. */
  sender_id: string | null
  sender_username: string
  created_at: string
  edited_at: string | null
  snippet: string
}

export type SearchFilters = {
  conversationId: string
  thread?: 'all' | 'only' | 'exclude'
  threadRootId?: string
  from: string
  /** Local calendar dates, `YYYY-MM-DD`. */
  since: string
  until: string
}

export const EMPTY_FILTERS: SearchFilters = { conversationId: '', from: '', since: '', until: '' }
export const MIN_SEARCH_CHARS = 2
export const MAX_SEARCH_CHARS = 100
const PAGE_SIZE = 20
const DEBOUNCE_MS = 350

function localDayStart(date: string, addDays = 0): string | null {
  const [year, month, day] = date.split('-').map(Number)
  if (!year || !month || !day) return null
  return new Date(year, month - 1, day + addDays).toISOString()
}

/** Query string for the search endpoint. Dates are local days: `since` starts at local midnight and `until` includes its whole day. */
export function buildSearchParams(text: string, filters: SearchFilters, cursor: string | null = null): URLSearchParams {
  const params = new URLSearchParams({ q: text.trim(), limit: String(PAGE_SIZE) })
  if (filters.conversationId) params.set('conversation_id', filters.conversationId)
  if (filters.thread && filters.thread !== 'all') params.set('thread', filters.thread)
  if (filters.threadRootId?.trim()) params.set('thread_root_id', filters.threadRootId.trim())
  if (filters.from.trim()) params.set('from', filters.from.trim().replace(/^@/, ''))
  const since = filters.since ? localDayStart(filters.since) : null
  if (since) params.set('since', since)
  const until = filters.until ? localDayStart(filters.until, 1) : null
  if (until) params.set('until', until)
  if (cursor) params.set('before', cursor)
  return params
}

type Data = { key: string; results: SearchHit[]; nextCursor: string | null; error: string }
type Page = { results: SearchHit[]; next_cursor: string | null }

/**
 * Debounced message search. Results are stored with the query they answer, so
 * a slow reply for an older query is never shown for the current one.
 */
export function useMessageSearch(text: string, filters: SearchFilters) {
  const trimmed = text.trim()
  const active = trimmed.length >= MIN_SEARCH_CHARS && trimmed.length <= MAX_SEARCH_CHARS
  const key = `${trimmed}\u0000${JSON.stringify(filters)}`
  const [data, setData] = useState<Data | null>(null)
  const [loadingMore, setLoadingMore] = useState(false)
  const latestKey = useRef(key)
  useEffect(() => { latestKey.current = key })

  useEffect(() => {
    if (!active) return
    const timer = window.setTimeout(() => {
      api<Page>(`/api/v1/search/messages?${buildSearchParams(trimmed, filters)}`)
        .then((page) => { if (latestKey.current === key) setData({ key, results: page.results ?? [], nextCursor: page.next_cursor ?? null, error: '' }) })
        .catch((cause: unknown) => { if (latestKey.current === key) setData({ key, results: [], nextCursor: null, error: errorMessage(cause, 'Search failed') }) })
    }, DEBOUNCE_MS)
    return () => window.clearTimeout(timer)
  }, [active, key, trimmed, filters])

  const current = active && data?.key === key ? data : null
  const nextCursor = current?.nextCursor ?? null
  const loadMore = useCallback(async () => {
    if (!nextCursor || loadingMore) return
    setLoadingMore(true)
    try {
      const page = await api<Page>(`/api/v1/search/messages?${buildSearchParams(trimmed, filters, nextCursor)}`)
      setData((existing) => existing && existing.key === key
        ? { ...existing, results: [...existing.results, ...(page.results ?? []).filter((hit) => !existing.results.some((known) => known.message_id === hit.message_id))], nextCursor: page.next_cursor ?? null }
        : existing)
    } catch (cause) {
      setData((existing) => existing && existing.key === key ? { ...existing, error: errorMessage(cause, 'Could not load more results') } : existing)
    } finally { setLoadingMore(false) }
  }, [nextCursor, loadingMore, trimmed, filters, key])

  return {
    /** `short` until enough text is typed, `loading` while a query is pending or running, then `done`. */
    state: !active ? ('short' as const) : current ? ('done' as const) : ('loading' as const),
    results: current?.results ?? [],
    error: current?.error ?? '',
    hasMore: nextCursor !== null,
    loadingMore,
    loadMore,
  }
}
