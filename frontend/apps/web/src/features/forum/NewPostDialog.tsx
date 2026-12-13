import { useRef, useState, type FormEvent } from 'react'
import { Dialog } from '../../components/Dialog'
import { api, errorMessage } from '../../lib/api'
import { uuid7 } from '../../lib/ids'
import type { ForumPost } from '../../types'

export const MAX_TITLE_LENGTH = 120

export function NewPostDialog({ channelId, onClose, onCreated }: { channelId: string; onClose: () => void; onCreated: (post: ForumPost) => void }) {
  const [title, setTitle] = useState('')
  const [content, setContent] = useState('')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  // Sending the same words again reuses the id, so a lost response does not make two posts.
  const retry = useRef<{ key: string; id: string } | null>(null)

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const key = JSON.stringify([title, content])
    if (retry.current?.key !== key) retry.current = { key, id: uuid7() }
    setPending(true)
    try {
      const result = await api<{ post: ForumPost }>(`/api/v1/channels/${channelId}/posts`, { method: 'POST', body: JSON.stringify({ client_message_id: retry.current.id, title, content }) })
      onCreated(result.post)
    } catch (cause) {
      setError(errorMessage(cause, 'Could not create the post'))
      setPending(false)
    }
  }

  return (
    <Dialog titleId="new-post-title" onClose={onClose}>
      <p className="eyebrow">FORUM</p>
      <h2 id="new-post-title">New post</h2>
      <form className="stack-form" onSubmit={submit}>
        <label>Title<input autoFocus required maxLength={MAX_TITLE_LENGTH} value={title} onChange={(event) => setTitle(event.target.value)} /></label>
        <label>Message<textarea required rows={6} maxLength={4000} value={content} onChange={(event) => setContent(event.target.value)} /></label>
        {error && <p role="alert">{error}</p>}
        <button className="primary-button" disabled={pending || !title.trim() || !content.trim()}>{pending ? 'Posting…' : 'Post'}</button>
      </form>
    </Dialog>
  )
}
