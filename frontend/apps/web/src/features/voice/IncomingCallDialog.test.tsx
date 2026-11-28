import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { IncomingCallDialog } from './IncomingCallDialog'
import { useVoiceCalls, type VoiceInvitation } from './useVoiceCalls'

const call: VoiceInvitation = { id: 'call-1', conversation_id: 'conversation-1', caller_id: 'caller-1', caller_username: 'alice', response: 'pending', created_at: '2026-11-28T00:00:00Z', expires_at: '2026-11-28T00:00:45Z' }

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('shows the caller and prevents duplicate responses while accepting', async () => {
  vi.stubGlobal('AudioContext', undefined)
  let finish: (() => void) | undefined
  const accept = vi.fn(() => new Promise<void>((resolve) => { finish = resolve }))
  render(<IncomingCallDialog call={call} onAccept={accept} onDecline={async () => {}} />)
  expect(screen.getByRole('heading', { name: 'alice is calling' })).toBeInTheDocument()
  const button = screen.getByRole('button', { name: 'Accept call' })
  fireEvent.click(button)
  expect(button).toBeDisabled()
  fireEvent.click(button)
  expect(accept).toHaveBeenCalledTimes(1)
  await act(async () => { finish?.(); await Promise.resolve() })
})

it('loads and accepts an incoming invitation', async () => {
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input) === '/api/v1/voice-calls') return new Response(JSON.stringify({ calls: [call] }), { status: 200 })
    if (String(input) === '/api/v1/voice-calls/call-1/response' && init?.method === 'POST') return new Response(JSON.stringify({ conversation_id: 'conversation-1' }), { status: 200 })
    return new Response('{}', { status: 404 })
  })
  vi.stubGlobal('fetch', fetchMock)
  const user = { id: 'user-1', username: 'bobby', created_at: '2026-11-28T00:00:00Z' }
  const onError = vi.fn()
  const { result } = renderHook(() => useVoiceCalls(user, onError))
  await waitFor(() => expect(result.current.calls).toHaveLength(1))
  let conversation: string | null = null
  await act(async () => { conversation = await result.current.respond(call, 'accepted') })
  expect(conversation).toBe('conversation-1')
  expect(result.current.calls).toHaveLength(0)
  expect(onError).not.toHaveBeenCalled()
})
