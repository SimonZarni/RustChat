import { useCallback, useEffect, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { ForumPost } from '../../types'

/** The post behind an open thread in a forum channel; does nothing elsewhere. */
export function useForumPost(channelId: string | undefined, postId: string, changed: unknown) {
  const [post, setPost] = useState<ForumPost | null>(null)
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const path = channelId ? `/api/v1/channels/${channelId}/posts/${postId}` : null

  const refresh = useCallback(async () => {
    if (!path) return
    // A post that cannot be loaded keeps the plain thread heading; the thread reports its own errors.
    try { setPost((await api<{ post: ForumPost }>(path)).post) } catch { setPost(null) }
  }, [path])

  useEffect(() => {
    void Promise.resolve().then(refresh)
  }, [refresh, changed])

  async function setClosed(closed: boolean) {
    if (!path) return
    setPending(true)
    try {
      await api(`${path}/closed`, { method: 'PUT', body: JSON.stringify({ closed }) })
      setError('')
      await refresh()
    } catch (cause) { setError(errorMessage(cause, closed ? 'Could not close the post' : 'Could not reopen the post')) }
    finally { setPending(false) }
  }

  return { post, pending, error, setClosed }
}
