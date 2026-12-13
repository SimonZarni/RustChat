import { useEffect, useRef, useState } from 'react'
import { activityLabel } from '../../lib/format'
import type { ForumPost, User } from '../../types'
import { NewPostDialog } from './NewPostDialog'
import { useForumPosts, type ForumSort } from './useForumPosts'

type Props = {
  channelId: string
  readOnly: boolean
  profiles: Record<string, User | undefined>
  changed: unknown
  openPostId?: string
  /** A post to open because a search result or pin pointed at it. */
  requestedPostId?: string | null
  onOpenPost: (postId: string) => void
  onShowLatest: () => void
}

export function ForumPanel({ channelId, readOnly, profiles, changed, openPostId, requestedPostId, onOpenPost, onShowLatest }: Props) {
  const [sort, setSort] = useState<ForumSort>('activity')
  const [composing, setComposing] = useState(false)
  const forum = useForumPosts(channelId, sort, changed)
  const opened = useRef<string | null>(null)

  useEffect(() => {
    const previous = opened.current
    opened.current = requestedPostId ?? null
    if (!requestedPostId || previous === requestedPostId) return
    onOpenPost(requestedPostId)
    // Finding an old post loaded that part of the history; return so new posts count as read.
    onShowLatest()
  }, [requestedPostId, onOpenPost, onShowLatest])

  return (
    <div className="forum-panel">
      <div className="forum-toolbar">
        <label>Sort<select value={sort} onChange={(event) => setSort(event.target.value as ForumSort)}>
          <option value="activity">Latest activity</option>
          <option value="newest">Newest</option>
        </select></label>
        <button type="button" className="primary-button compact" disabled={readOnly} onClick={() => setComposing(true)}>New post</button>
      </div>
      {forum.error && <p className="forum-status" role="alert">{forum.error} <button type="button" onClick={() => void forum.refresh()}>Retry</button></p>}
      {forum.loading && <p className="forum-status" role="status">Loading posts…</p>}
      {!forum.loading && !forum.error && forum.posts.length === 0 && <p className="forum-status">No posts yet.</p>}
      <ul className="forum-posts" aria-label="Posts">
        {forum.posts.map((post) => <PostRow key={post.message.id} post={post} selected={post.message.id === openPostId} author={authorName(post, profiles)} onOpen={() => onOpenPost(post.message.id)} />)}
      </ul>
      {forum.hasMore && <button type="button" className="forum-more" disabled={forum.loadingMore} onClick={() => void forum.loadMore()}>{forum.loadingMore ? 'Loading…' : 'Load more posts'}</button>}
      {composing && <NewPostDialog channelId={channelId} onClose={() => setComposing(false)} onCreated={(post) => { setComposing(false); void forum.refresh(); onOpenPost(post.message.id) }} />}
    </div>
  )
}

function authorName(post: ForumPost, profiles: Record<string, User | undefined>) {
  const sender = post.message.sender_id
  return (sender ? profiles[sender]?.username : post.message.webhook_name) ?? 'member'
}

function PostRow({ post, author, selected, onOpen }: { post: ForumPost; author: string; selected: boolean; onOpen: () => void }) {
  const replies = post.message.reply_count ?? 0
  return (
    <li>
      <button type="button" className={selected ? 'forum-post selected' : 'forum-post'} aria-current={selected || undefined} onClick={onOpen}>
        <strong>{post.title}</strong>
        <span className="forum-excerpt">{post.message.deleted_at ? 'This message was deleted.' : post.message.content}</span>
        <small>
          {author} · {replies === 1 ? '1 reply' : `${replies} replies`} · {activityLabel(post.last_activity_at)}
          {post.closed && <span className="forum-badge">Closed</span>}
          {post.unread_count > 0 && <span className="forum-badge unread">{post.unread_count} new</span>}
        </small>
      </button>
    </li>
  )
}
