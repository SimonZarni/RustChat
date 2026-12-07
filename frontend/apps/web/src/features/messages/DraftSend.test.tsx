import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { MessageComposer } from './MessageComposer'

beforeEach(() => {
  localStorage.clear(); sessionStorage.clear()
  let draft = '', revision = 0
  vi.stubGlobal('fetch', vi.fn(async (_path: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method === 'PUT') { draft = JSON.parse(String(init.body)).content; revision++ }
    return new Response(JSON.stringify({ content: draft, revision }))
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('preserves text typed while a send is in progress', async () => {
  let finish!: () => void
  const onSend = vi.fn(() => new Promise<void>((resolve) => { finish = resolve }))
  render(<MessageComposer userId="me" conversationId="c" placeholder="Message" readOnly={false} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onTyping={vi.fn()} onSend={onSend} />)
  const input = screen.getByLabelText('Write a message') as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'first message' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(onSend).toHaveBeenCalled())
  fireEvent.change(input, { target: { value: 'next message' } })
  await act(async () => finish())
  await waitFor(() => expect(input.value).toBe('next message'))
  expect(localStorage.getItem('rustchat:draft:me:c')).toBe('next message')
})

it('does not discard the draft when sending fails', async () => {
  const onSend = vi.fn(async () => { throw new Error('offline') })
  render(<MessageComposer userId="me" conversationId="c" placeholder="Message" readOnly={false} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onTyping={vi.fn()} onSend={onSend} />)
  const input = screen.getByLabelText('Write a message') as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'keep me' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(onSend).toHaveBeenCalled())
  expect(input.value).toBe('keep me')
})

it('does not clear text deliberately retyped while the send is in flight', async () => {
  let finish!: () => void
  const onSend = vi.fn(() => new Promise<void>((resolve) => { finish = resolve }))
  render(<MessageComposer userId="me" conversationId="c" placeholder="Message" readOnly={false} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onTyping={vi.fn()} onSend={onSend} />)
  const input = screen.getByLabelText('Write a message') as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'again' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(onSend).toHaveBeenCalled())
  fireEvent.change(input, { target: { value: '' } })
  fireEvent.change(input, { target: { value: 'again' } })
  await act(async () => finish())
  expect(input.value).toBe('again')
})

it('shows a restored quote preview and sends its synchronized target', async () => {
  let content = 'answer', revision = 1, reply: string | null = 'quoted-id'
  vi.stubGlobal('fetch', vi.fn(async (_path: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method === 'PUT') { const body = JSON.parse(String(init.body)); content = body.content; reply = body.reply_to_message_id; revision++ }
    return new Response(JSON.stringify({ content, revision, reply_to_message_id: reply, reply_to_preview: reply ? 'quoted text' : null }))
  }))
  const onSend = vi.fn(async () => {})
  render(<MessageComposer userId="me" conversationId="c" placeholder="Message" readOnly={false} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onTyping={vi.fn()} onSend={onSend} />)
  expect(await screen.findByText('Replying to: quoted text')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(onSend).toHaveBeenCalledWith('answer', [], expect.objectContaining({ replyToId: 'quoted-id' }), expect.any(String)))
})

it('sends without a saved draft when the draft limit is reached, and does not revive the text later', async () => {
  let full = true
  const writes: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (_path: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method !== 'PUT') return new Response(JSON.stringify({ content: '', revision: 0 }))
    const { content } = JSON.parse(String(init.body)) as { content: string }
    writes.push(content)
    if (full) return new Response(JSON.stringify({ error: { code: 'DRAFT_LIMIT', message: 'limit' } }), { status: 409 })
    return new Response(JSON.stringify({ content, revision: 1 }))
  }))
  const onSend = vi.fn(async () => {})
  render(<MessageComposer userId="me" conversationId="c" placeholder="Message" readOnly={false} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onTyping={vi.fn()} onSend={onSend} />)
  const input = screen.getByLabelText('Write a message') as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'still deliverable' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(onSend).toHaveBeenCalledWith('still deliverable', [], { userId: 'me', replyToId: null }, expect.any(String)))
  await waitFor(() => expect(input.value).toBe(''))
  // Room frees up: the message already sent must not be written back as a draft.
  full = false
  writes.length = 0
  await act(async () => { window.dispatchEvent(new Event('focus')) })
  await act(async () => { await new Promise((resolve) => window.setTimeout(resolve, 20)) })
  expect(writes).not.toContain('still deliverable')
  expect(input.value).toBe('')
})
