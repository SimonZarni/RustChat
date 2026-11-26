import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { ChannelsSection } from './ManagerSections'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('loads and updates a text channel slow mode setting', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method === 'PUT' ? new Response(null, { status: 204 }) : new Response(JSON.stringify({ seconds: 0 }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  const prompt = vi.fn(async () => '30')
  render(<DialogsContext.Provider value={{ prompt, confirm: async () => true }}><ChannelsSection communityId="c1" channels={[{ id: 'ch1', community_id: 'c1', conversation_id: 'v1', category_id: null, channel_type: 'text', name: 'chat', description: '', position: 0, read_only: false, created_at: '2026-01-01T00:00:00Z' }]} categories={[]} setChannels={() => {}} onChannelDeleted={() => {}} onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Slow mode for chat' }))
  await screen.findByText('Slow mode set to 30 seconds for #chat.')
  expect(prompt).toHaveBeenCalledWith(expect.objectContaining({ initialValue: '0' }))
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/channels/ch1/slow-mode', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ seconds: 30 }) }))
})
