import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { MessageComposer } from './MessageComposer'

let stored: { id: string; file_name: string; byte_size: number }[]
let calls: { path: string; method: string }[]

beforeEach(() => {
  localStorage.clear()
  stored = [{ id: 'elsewhere', file_name: 'from-phone.png', byte_size: 2048 }]
  calls = []
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    calls.push({ path, method: init?.method ?? 'GET' })
    if (path.includes('/draft/attachments')) return new Response(JSON.stringify({ attachments: stored }), { status: 200 })
    if (init?.method === 'DELETE') return new Response(null, { status: 204 })
    return new Response(JSON.stringify({ content: '', revision: 0 }), { status: 200 })
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const show = (onSend = vi.fn().mockResolvedValue(undefined), threadRootId?: string) =>
  render(<MessageComposer userId="me" conversationId="dm-1" threadRootId={threadRootId} placeholder="Message" readOnly={false} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onSend={onSend} onTyping={vi.fn()} />)
const deletes = () => calls.filter((call) => call.method === 'DELETE')

it('offers a file attached on another device and keeps it when leaving', async () => {
  const view = show()
  await screen.findByText('from-phone.png')
  expect(screen.getByText(/kept for 24 hours/)).toBeInTheDocument()
  view.unmount()
  expect(deletes()).toEqual([])
})

it('asks for the files of its own thread', async () => {
  show(undefined, 'root-1')
  await waitFor(() => expect(calls.some((call) => call.path === '/api/v1/conversations/dm-1/draft/attachments?thread_root_id=root-1')).toBe(true))
})

it('deletes a restored file when removed, without a slower answer bringing it back', async () => {
  show()
  fireEvent.click(await screen.findByRole('button', { name: 'Remove from-phone.png' }))
  expect(deletes()).toEqual([{ path: '/api/v1/attachments/elsewhere', method: 'DELETE' }])
  await act(async () => { window.dispatchEvent(new Event('focus')) })
  expect(screen.queryByText('from-phone.png')).not.toBeInTheDocument()
})

it('drops a file that was sent or removed on another device', async () => {
  show()
  await screen.findByText('from-phone.png')
  stored = []
  await act(async () => { window.dispatchEvent(new Event('focus')) })
  await waitFor(() => expect(screen.queryByText('from-phone.png')).not.toBeInTheDocument())
})

it('sends a restored file with the message', async () => {
  const onSend = vi.fn().mockResolvedValue(undefined)
  show(onSend)
  await screen.findByText('from-phone.png')
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(onSend).toHaveBeenCalledWith('', ['elsewhere'], expect.anything(), expect.any(String)))
  await waitFor(() => expect(screen.queryByText('from-phone.png')).not.toBeInTheDocument())
})
