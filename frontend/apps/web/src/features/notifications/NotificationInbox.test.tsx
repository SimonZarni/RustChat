import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { NotificationDialog } from './NotificationDialog'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })
const item = (id: string) => ({ id, kind: 'mention' as const, actor_id: 'u', actor_username: id, conversation_id: 'c', message_id: 'm', community_id: null, event_type: null, created_at: '2026-01-01T00:00:00Z', read_at: null })

it('pages and filters history and marks only selected notifications read', async () => {
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input).endsWith('/read-selected') && init?.method === 'PUT') return new Response(null, { status: 204 })
    const earlier = String(input).includes('before_id=')
    return new Response(JSON.stringify({ notifications: earlier ? [item('older')] : [item('first'), item('second')], unread_count: 3, next_cursor: earlier ? null : { created_at: '2026-01-01T00:00:00Z', id: 'cursor' } }))
  })
  vi.stubGlobal('fetch', fetchMock)
  const refresh = vi.fn(async () => {})
  render(<NotificationDialog items={[]} unreadCount={3} onClose={vi.fn()} onRead={vi.fn(async () => {})} onReadAll={vi.fn(async () => {})} onRefresh={refresh} onOpenConversation={vi.fn()} onOpenFriends={vi.fn()} onOpenCommunity={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Load earlier notifications' }))
  expect(await screen.findByRole('checkbox', { name: /older/ })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('checkbox', { name: /first/ }))
  fireEvent.click(screen.getByRole('checkbox', { name: /older/ }))
  fireEvent.click(screen.getByRole('button', { name: 'Mark selected read (2)' }))
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce())
  const request = fetchMock.mock.calls.find(([url]) => String(url).endsWith('/read-selected'))
  expect(JSON.parse(String(request?.[1]?.body))).toEqual({ notification_ids: ['first', 'older'] })
  fireEvent.change(screen.getByLabelText('Read status'), { target: { value: 'unread' } })
  fireEvent.change(screen.getByLabelText('Type'), { target: { value: 'mention' } })
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining('read=unread&kind=mention'), expect.anything()))
})

it('keeps the selection and reports an error if the bulk request fails', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).endsWith('/read-selected') ? new Response('{}', { status: 500 }) : new Response(JSON.stringify({ notifications: [item('first')], unread_count: 1 }))))
  render(<NotificationDialog items={[]} unreadCount={1} onClose={vi.fn()} onRead={vi.fn(async () => {})} onReadAll={vi.fn(async () => {})} onRefresh={vi.fn(async () => {})} onOpenConversation={vi.fn()} onOpenFriends={vi.fn()} onOpenCommunity={vi.fn()} />)
  const checkbox = await screen.findByRole('checkbox', { name: /first/ })
  fireEvent.click(checkbox)
  fireEvent.click(screen.getByRole('button', { name: 'Mark selected read (1)' }))
  expect(await screen.findByRole('alert')).toBeInTheDocument()
  expect(checkbox).toBeChecked()
})
