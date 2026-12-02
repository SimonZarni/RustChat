import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { JoinControlsPanel } from './JoinControlsPanel'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })
it('loads and saves join protection', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method === 'PUT' ? new Response(null, { status: 204 }) : new Response(JSON.stringify({ join_limit: 0, pause_seconds: 300, paused_until: null }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<JoinControlsPanel communityId="community" onError={vi.fn()} />)
  fireEvent.click(screen.getByRole('button', { name: 'Configure join protection' }))
  fireEvent.change(await screen.findByLabelText('Joins per minute'), { target: { value: '5' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save join protection' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/community/join-controls', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ join_limit: 5, pause_seconds: 300 }) })))
  expect(await screen.findByRole('status')).toHaveTextContent('Join controls saved')
})

it('reports loading failures and allows retry', async () => {
  const fetchMock = vi.fn().mockRejectedValueOnce(new Error('offline')).mockResolvedValueOnce(new Response(JSON.stringify({ join_limit: 0, pause_seconds: 300, paused_until: null }), { status: 200 }))
  const onError = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  render(<JoinControlsPanel communityId="community" onError={onError} />)
  fireEvent.click(screen.getByRole('button', { name: 'Configure join protection' }))
  await waitFor(() => expect(onError).toHaveBeenCalledWith('offline'))
  fireEvent.click(screen.getByRole('button', { name: 'Configure join protection' }))
  expect(await screen.findByLabelText('Joins per minute')).toBeInTheDocument()
})
