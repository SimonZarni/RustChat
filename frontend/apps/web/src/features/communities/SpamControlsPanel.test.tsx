import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { SpamControlsPanel } from './SpamControlsPanel'
afterEach(() => { cleanup(); vi.unstubAllGlobals() })
it('loads and saves the community controls', async () => {
  const fetchMock = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => init?.method === 'PUT' ? new Response(null, { status: 204 }) : new Response(JSON.stringify({ message_limit: 10, new_member_limit: 2, new_member_hours: 24, mention_limit: 3, duplicate_limit: 2 }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<SpamControlsPanel communityId="community" onError={vi.fn()} />)
  fireEvent.click(screen.getByRole('button', { name: 'Configure spam controls' }))
  const field = await screen.findByLabelText('Distinct mentions per message (0 disables)')
  fireEvent.change(field, { target: { value: '4' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save spam controls' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/community/spam-settings', expect.objectContaining({ method: 'PUT', body: expect.stringContaining('"mention_limit":4') })))
  expect(await screen.findByText('Spam controls saved.')).toBeInTheDocument()
})

it('rejects a new-member limit above the regular limit', async () => {
  const fetchMock = vi.fn(async () => new Response(JSON.stringify({ message_limit: 10, new_member_limit: 2, new_member_hours: 24, mention_limit: 3, duplicate_limit: 2 }), { status: 200 }))
  const error = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  render(<SpamControlsPanel communityId="community" onError={error} />)
  fireEvent.click(screen.getByRole('button', { name: 'Configure spam controls' }))
  fireEvent.change(await screen.findByLabelText('Messages per new member per minute (0 uses regular limit)'), { target: { value: '11' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save spam controls' }))
  expect(error).toHaveBeenCalledWith(expect.stringContaining('cannot exceed'))
  expect(fetchMock).toHaveBeenCalledTimes(1)
})
