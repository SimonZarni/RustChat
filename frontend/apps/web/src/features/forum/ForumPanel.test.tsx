import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import '@testing-library/jest-dom/vitest'
import { afterEach, expect, it, vi } from 'vitest'
import type { ForumPost, User } from '../../types'
import { ForumPanel } from './ForumPanel'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const profiles = { ann: { id: 'ann', username: 'ann' } as User }

function forumPost(id: string, title: string, extra: Partial<ForumPost> = {}): ForumPost {
  return {
    message: { id, conversation_id: 'forum', sender_id: 'ann', sequence: 1, client_message_id: id, content: `${title} body`, created_at: '2026-12-13T00:00:00Z', reply_count: 1 },
    title, closed: false, can_close: false, last_activity_at: '2026-12-13T00:00:00Z', unread_count: 0, ...extra,
  }
}

function panel(props: Partial<Parameters<typeof ForumPanel>[0]> = {}) {
  const handlers = { onOpenPost: vi.fn(), onShowLatest: vi.fn() }
  const view = render(<ForumPanel channelId="help" readOnly={false} profiles={profiles} changed={0} {...handlers} {...props} />)
  return { ...handlers, view }
}

it('lists posts with their state and opens one', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => json({ posts: [forumPost('a', 'Install help', { closed: true, unread_count: 2 })], next_cursor: null })))
  const { onOpenPost } = panel()
  const row = await screen.findByRole('button', { name: /Install help/ })
  expect(row).toHaveTextContent('ann · 1 reply')
  expect(row).toHaveTextContent('Closed')
  expect(row).toHaveTextContent('2 new')
  fireEvent.click(row)
  expect(onOpenPost).toHaveBeenCalledWith('a')
  expect(screen.queryByRole('button', { name: 'Load more posts' })).not.toBeInTheDocument()
})

it('sorts by newest and loads further pages', async () => {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('before=')) return json({ posts: [forumPost('b', 'Older')], next_cursor: null })
    return json({ posts: [forumPost('a', 'Latest')], next_cursor: '1_a' })
  })
  vi.stubGlobal('fetch', fetchMock)
  panel()
  fireEvent.click(await screen.findByRole('button', { name: 'Load more posts' }))
  expect(await screen.findByRole('button', { name: /Older/ })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: /Latest.*body/ })).toBeInTheDocument()
  fireEvent.change(screen.getByLabelText('Sort'), { target: { value: 'newest' } })
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining('sort=newest'), expect.anything()))
})

it('reloads when a reply arrives', async () => {
  let posts = [forumPost('a', 'Question')]
  vi.stubGlobal('fetch', vi.fn(async () => json({ posts, next_cursor: null })))
  panel()
  await screen.findByRole('button', { name: /Question/ })
  posts = [forumPost('a', 'Question', { unread_count: 3 })]
  window.dispatchEvent(new Event('rustchat:thread-updated'))
  expect(await screen.findByText('3 new')).toBeInTheDocument()
})

it('creates a post, keeping the same id when the first attempt fails', async () => {
  const sent: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method !== 'POST') return json({ posts: [], next_cursor: null })
    sent.push(JSON.parse(String(init.body)).client_message_id)
    return sent.length === 1 ? json({ error: { message: 'Slow mode is on.' } }, 429) : json({ post: forumPost('new', 'Hello') }, 201)
  }))
  const { onOpenPost } = panel()
  expect(await screen.findByText('No posts yet.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'New post' }))
  fireEvent.change(screen.getByLabelText('Title'), { target: { value: 'Hello' } })
  fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'World' } })
  fireEvent.click(screen.getByRole('button', { name: 'Post' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Slow mode is on.')
  fireEvent.click(screen.getByRole('button', { name: 'Post' }))
  await waitFor(() => expect(onOpenPost).toHaveBeenCalledWith('new'))
  expect(sent).toHaveLength(2)
  expect(sent[1]).toBe(sent[0])
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
})

it('offers no new post in a read-only forum and reports a failed load', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => json({ error: { message: 'Resource not found.' } }, 404)))
  panel({ readOnly: true })
  expect(await screen.findByRole('alert')).toHaveTextContent('Resource not found.')
  expect(screen.getByRole('button', { name: 'New post' })).toBeDisabled()
  expect(screen.getByRole('button', { name: 'Retry' })).toBeInTheDocument()
})

it('opens the post a search result points at', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => json({ posts: [], next_cursor: null })))
  const { onOpenPost, onShowLatest } = panel({ requestedPostId: 'found' })
  await waitFor(() => expect(onOpenPost).toHaveBeenCalledExactlyOnceWith('found'))
  expect(onShowLatest).toHaveBeenCalled()
})
