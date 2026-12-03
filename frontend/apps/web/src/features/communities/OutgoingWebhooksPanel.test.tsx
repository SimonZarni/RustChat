import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { OutgoingWebhooksPanel } from './OutgoingWebhooksPanel'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })
it('creates an integration, shows its secret once and changes event selection', async () => {
  const hook = { id: 'h1', name: 'Monitor', destination_host: 'example.com', events: ['message.created'], enabled: true }
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => {
    if (init?.method === 'POST') return new Response(JSON.stringify({ webhook: hook, secret: 'one-time-secret' }), { status: 201 })
    if (init?.method === 'PUT') return new Response(null, { status: 204 })
    return new Response(JSON.stringify({ webhooks: [] }), { status: 200 })
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ confirm: async () => true, prompt: async () => null }}><OutgoingWebhooksPanel communityId="c1" onError={vi.fn()} /></DialogsContext.Provider>)
  await screen.findByText('No outgoing webhooks yet.')
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Monitor' } })
  fireEvent.change(screen.getByLabelText('HTTPS destination'), { target: { value: 'https://example.com/secret' } })
  fireEvent.click(screen.getByRole('button', { name: 'Create outgoing webhook' }))
  expect(await screen.findByDisplayValue('one-time-secret')).toBeInTheDocument()
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/outgoing-webhooks', expect.objectContaining({ method: 'POST', body: JSON.stringify({ name: 'Monitor', destination: 'https://example.com/secret', events: ['message.created'] }) }))
  fireEvent.click(screen.getByRole('button', { name: 'Done' }))
  expect(screen.queryByDisplayValue('one-time-secret')).not.toBeInTheDocument()
  const entry = screen.getByRole('heading', { name: 'Monitor' }).closest('article')!
  const join = Array.from(entry.querySelectorAll('input')).find((input) => input.parentElement?.textContent?.includes('Member joins'))!
  fireEvent.click(join)
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/outgoing-webhooks/h1', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ enabled: true, events: ['message.created', 'member.joined'] }) })))
})

it('pauses an integration and loads delivery history', async () => {
  const hook = { id: 'h2', name: 'Events', destination_host: 'example.com', events: ['member.joined'], enabled: true, dropped_events: 1 }
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    if (init?.method === 'PUT') return new Response(null, { status: 204 })
    if (url.endsWith('/deliveries')) return new Response(JSON.stringify({ deliveries: [{ id: 'd1', event_type: 'member.joined', attempts: 2, outcome: 'delivered', last_status: 200, created_at: '2026-12-01T00:00:00Z' }], next_cursor: null }), { status: 200 })
    return new Response(JSON.stringify({ webhooks: [hook] }), { status: 200 })
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ confirm: async () => true, prompt: async () => null }}><OutgoingWebhooksPanel communityId="c1" onError={vi.fn()} /></DialogsContext.Provider>)
  await screen.findByRole('heading', { name: 'Events' })
  expect(screen.getByText(/1 event dropped/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Delivery history' }))
  expect(await screen.findByText(/member.joined · delivered · 2 attempts · HTTP 200/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Pause' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/outgoing-webhooks/h2', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ enabled: false, events: ['member.joined'] }) })))
})
