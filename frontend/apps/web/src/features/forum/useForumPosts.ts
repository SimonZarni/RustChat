import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { ForumPost } from '../../types'

export type ForumSort = 'activity' | 'newest'

type PostPage = { posts: ForumPost[]; next_cursor: string | null }

const PAGE_SIZE = 20
const MAX_REFRESH = 50
// Raised by replies, reconnects and marking a thread read.
const REFRESH_EVENTS = ['rustchat:thread-updated', 'rustchat:thread-reconnected', 'rustchat:thread-inbox-updated']

/** The posts of one forum channel. `changed` is anything that differs when a post is made, edited or closed. */
export function useForumPosts(channelId: string, sort: ForumSort, changed: unknown) {
  const [posts, setPosts] = useState<ForumPost[]>([])
  const [cursor, setCursor] = useState<string | null>(null)
  const [loading, setLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const [error, setError] = useState('')
  const generation = useRef(0)
  const shown = useRef(0)
  const path = `/api/v1/channels/${channelId}/posts`

  /** Reloads from the top, keeping as many posts as are already shown (up to one page of the server's). */
  const refresh = useCallback(async () => {
    const request = ++generation.current
    const limit = Math.min(Math.max(shown.current, PAGE_SIZE), MAX_REFRESH)
    try {
      const page = await api<PostPage>(`${path}?sort=${sort}&limit=${limit}`)
      if (request !== generation.current) return
      shown.current = page.posts.length
      setPosts(page.posts)
      setCursor(page.next_cursor)
      setError('')
    } catch (cause) {
      if (request === generation.current) setError(errorMessage(cause, 'Could not load posts'))
    } finally {
      if (request === generation.current) setLoading(false)
    }
  }, [path, sort])

  useEffect(() => {
    // Started from a resolved promise so the effect itself sets no state.
    void Promise.resolve().then(refresh)
  }, [refresh, changed])

  useEffect(() => {
    const update = () => { void refresh() }
    for (const name of REFRESH_EVENTS) window.addEventListener(name, update)
    return () => { for (const name of REFRESH_EVENTS) window.removeEventListener(name, update) }
  }, [refresh])

  async function loadMore() {
    if (!cursor || loadingMore) return
    const request = generation.current
    setLoadingMore(true)
    try {
      const page = await api<PostPage>(`${path}?sort=${sort}&limit=${PAGE_SIZE}&before=${encodeURIComponent(cursor)}`)
      if (request !== generation.current) return
      setPosts((current) => {
        const known = new Set(current.map((post) => post.message.id))
        const next = [...current, ...page.posts.filter((post) => !known.has(post.message.id))]
        shown.current = next.length
        return next
      })
      setCursor(page.next_cursor)
    } catch (cause) { setError(errorMessage(cause, 'Could not load more posts')) }
    finally { setLoadingMore(false) }
  }

  return { posts, loading, loadingMore, error, hasMore: cursor !== null, loadMore, refresh }
}
