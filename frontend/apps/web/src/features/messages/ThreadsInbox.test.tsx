import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { ThreadsInbox } from './ThreadsInbox'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })
const item = (id: string, unread = 0) => ({ root_id: id, conversation_id: 'c', community_id: 'community', conversation_name: 'general', preview: `Root ${id}`, activity_at: '2026-12-01T00:00:00Z', unread_count: unread })
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status })

it('loads unread threads, pages, opens a thread, and refreshes on changes', async () => {
  let changed = false
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    if (String(input).includes('before=')) return json({ threads: changed ? [] : [item('b')], next_cursor: null })
    return json({ threads: changed ? [item('a')] : [item('a', 2)], next_cursor: 'cursor' })
  })
  vi.stubGlobal('fetch', fetchMock)
  const open = vi.fn()
  render(<ThreadsInbox onClose={vi.fn()} onOpen={open} />)
  expect(await screen.findByText(/2 unread replies/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Load more threads' }))
  expect(await screen.findByText('Root b')).toBeInTheDocument()
  fireEvent.click(screen.getByText('Root b'))
  expect(open).toHaveBeenCalledWith(expect.objectContaining({ root_id: 'b', conversation_id: 'c' }))
  changed = true
  window.dispatchEvent(new Event('rustchat:thread-inbox-updated'))
  await waitFor(() => expect(screen.queryByText(/2 unread replies/)).not.toBeInTheDocument())
  expect(screen.queryByText('Root b')).not.toBeInTheDocument()
})

it('reports errors and retries', async () => {
  let fail = true
  vi.stubGlobal('fetch', vi.fn(async () => fail ? json({ error: { message: 'Unavailable' } }, 503) : json({ threads: [], next_cursor: null })))
  render(<ThreadsInbox onClose={vi.fn()} onOpen={vi.fn()} />)
  expect(await screen.findByRole('alert')).toHaveTextContent('Unavailable')
  fail = false
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(await screen.findByText('No followed threads yet.')).toBeInTheDocument()
})
