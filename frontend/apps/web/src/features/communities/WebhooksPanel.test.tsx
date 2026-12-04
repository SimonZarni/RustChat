import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import type { Channel } from '../../types'
import { WebhooksPanel } from './WebhooksPanel'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const channel: Channel = { id: 'ch1', community_id: 'c1', conversation_id: 'v1', category_id: null, channel_type: 'text', name: 'alerts', description: '', position: 0, read_only: false, created_at: '2026-01-01T00:00:00Z' }
const existing = { id: 'w1', channel_id: 'ch1', name: 'Deploy bot', created_at: '2026-01-01T00:00:00Z', last_used_at: null }

function setup(extra: { prompt?: string | null; confirm?: boolean; failList?: boolean } = {}) {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => {
    if (init?.method === 'POST') return new Response(JSON.stringify({ webhook: { ...existing, id: 'w2', name: 'Monitor' }, token: 'SECRET', url_path: '/api/v1/webhooks/w2/SECRET' }), { status: 201 })
    if (init?.method === 'DELETE') return new Response(null, { status: 204 })
    if (extra.failList) return new Response(JSON.stringify({ error: { code: 'NOT_FOUND', message: 'Not found.' } }), { status: 404 })
    return new Response(JSON.stringify({ webhooks: [existing] }), { status: 200 })
  })
  vi.stubGlobal('fetch', fetchMock)
  const onError = vi.fn()
  const onClose = vi.fn()
  const prompt = vi.fn(async () => extra.prompt === undefined ? 'Monitor' : extra.prompt)
  const confirm = vi.fn(async () => extra.confirm ?? true)
  render(<DialogsContext.Provider value={{ prompt, confirm }}><WebhooksPanel communityId="c1" channel={channel} onClose={onClose} onError={onError} /></DialogsContext.Provider>)
  return { fetchMock, onError, onClose, prompt, confirm }
}

it('lists the channel webhooks without any secret', async () => {
  const { fetchMock } = setup()
  expect(await screen.findByText(/Deploy bot/)).toBeInTheDocument()
  expect(screen.getByText(/never used/)).toBeInTheDocument()
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/channels/ch1/webhooks', expect.anything())
})

it('creates a webhook, shows its full URL once and hides it when the webhook is deleted', async () => {
  const { fetchMock } = setup()
  await screen.findByText(/Deploy bot/)
  fireEvent.click(screen.getByRole('button', { name: 'New webhook' }))
  const field = await screen.findByLabelText('Webhook URL') as HTMLInputElement
  expect(field.value).toBe(`${window.location.origin}/api/v1/webhooks/w2/SECRET`)
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/channels/ch1/webhooks', expect.objectContaining({ method: 'POST', body: JSON.stringify({ name: 'Monitor' }) }))
  expect(screen.getByText(/will not be shown again/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Delete webhook Monitor' }))
  await vi.waitFor(() => expect(screen.queryByRole('button', { name: 'Delete webhook Monitor' })).not.toBeInTheDocument())
  expect(screen.queryByLabelText('Webhook URL')).not.toBeInTheDocument()
})

it('does nothing when the name prompt is cancelled', async () => {
  const { fetchMock } = setup({ prompt: null })
  await screen.findByText(/Deploy bot/)
  fireEvent.click(screen.getByRole('button', { name: 'New webhook' }))
  await Promise.resolve()
  expect(fetchMock.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(0)
})

it('deletes only after confirmation', async () => {
  const declined = setup({ confirm: false })
  await screen.findByText(/Deploy bot/)
  fireEvent.click(screen.getByRole('button', { name: 'Delete webhook Deploy bot' }))
  await Promise.resolve()
  expect(declined.fetchMock.mock.calls.filter(([, init]) => init?.method === 'DELETE')).toHaveLength(0)
  cleanup()
  const accepted = setup()
  await screen.findByText(/Deploy bot/)
  fireEvent.click(screen.getByRole('button', { name: 'Delete webhook Deploy bot' }))
  await screen.findByText('No webhooks yet.')
  expect(accepted.fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/channels/ch1/webhooks/w1', expect.objectContaining({ method: 'DELETE' }))
})

it('reports a load failure once instead of retrying', async () => {
  const { onError, fetchMock } = setup({ failList: true })
  await vi.waitFor(() => expect(onError).toHaveBeenCalledWith('Not found.'))
  expect(fetchMock).toHaveBeenCalledTimes(1)
})

it('rotates a webhook only after confirmation and displays the replacement URL', async () => {
  const { fetchMock, confirm } = setup()
  await screen.findByText(/Deploy bot/)
  fireEvent.click(screen.getByRole('button', { name: 'Rotate webhook Deploy bot' }))
  expect(await screen.findByLabelText('Webhook URL')).toHaveValue(`${window.location.origin}/api/v1/webhooks/w2/SECRET`)
  expect(confirm).toHaveBeenCalled()
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/channels/ch1/webhooks/w1/rotate', expect.objectContaining({ method: 'POST' }))
})
