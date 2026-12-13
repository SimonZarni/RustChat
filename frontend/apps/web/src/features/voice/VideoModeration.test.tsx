import axe from 'axe-core'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { VoiceRoomDialog } from './VoiceRoomDialog'

type Handler = (...args: unknown[]) => void

const state = vi.hoisted(() => ({ cameraOn: false, remote: [] as unknown[], handlers: new Map<string, Handler[]>(), local: null as unknown, camera: vi.fn(async (_enabled: boolean): Promise<unknown> => undefined), unpublish: vi.fn(async (_track: unknown) => {}) }))
vi.mock('livekit-client', () => {
  class Room {
    localParticipant = {
      identity: 'me', name: 'Me', isSpeaking: false, isMicrophoneEnabled: false, isScreenShareEnabled: false, connectionQuality: 'good', permissions: undefined as unknown,
      setCameraEnabled: state.camera, unpublishTrack: state.unpublish,
      get isCameraEnabled() { return state.cameraOn },
      getTrackPublication: (source: string) => (state.cameraOn && source === 'camera' ? { isMuted: false, videoTrack: { attach: () => {}, detach: () => {} } } : undefined),
    }
    constructor() { state.local = this.localParticipant }
    get remoteParticipants() { return new Map(state.remote.map((participant, index) => [String(index), participant])) }
    connect = async () => {}
    disconnect() {}
    on(event: string, handler: Handler) { state.handlers.set(event, [...(state.handlers.get(event) ?? []), handler]); return this }
    off() { return this }
    getActiveDevice() { return '' }
  }
  const names = ['ParticipantConnected', 'ParticipantDisconnected', 'ActiveSpeakersChanged', 'TrackSubscribed', 'TrackUnsubscribed', 'Reconnecting', 'Reconnected', 'Disconnected', 'ConnectionQualityChanged', 'TrackMuted', 'TrackUnmuted', 'LocalTrackPublished', 'LocalTrackUnpublished', 'TrackPublished', 'TrackUnpublished', 'ParticipantPermissionsChanged']
  return { Room, Participant: class {}, Track: { Kind: { Audio: 'audio' }, Source: { Camera: 'camera', ScreenShare: 'screen_share' } }, RoomEvent: Object.fromEntries(names.map((name) => [name, name])) }
})

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.clearAllMocks(); state.cameraOn = false; state.remote = []; state.handlers.clear() })

const bobWithCamera = { identity: 'bob', name: 'Bob', isSpeaking: false, isMicrophoneEnabled: true, isCameraEnabled: true, isScreenShareEnabled: false, getTrackPublication: (source: string) => (source === 'camera' ? { isMuted: true } : undefined) }

/** The API as a channel's voice room sees it; records what was asked of it. */
function server({ canModerate = false, blocked = [] as { user_id: string; username: string }[], videoLimit = 8, stopFails = false } = {}) {
  const asked: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    asked.push(`${init?.method ?? 'GET'} ${url}`)
    if (url.endsWith('/voice-token')) return Response.json({ url: 'wss://voice.test', token: 'test', expires_at: 1, sources: ['microphone', 'camera'], video_limit: videoLimit })
    if (init?.method === 'PUT' && stopFails) return Response.json({ error: { message: 'The voice server could not be reached. Try again.' } }, { status: 502 })
    if (init?.method) return new Response(null, { status: 204 })
    return Response.json({ can_moderate: canModerate, members: blocked })
  }))
  return asked
}

const join = () => render(<VoiceRoomDialog target={{ title: 'stage', tokenPath: '/api/v1/channels/c1/voice-token', channelId: 'c1', autoJoin: true }} onClose={() => {}} onError={() => {}} />)

it('lets a moderator turn off someone\'s video and allow it again', async () => {
  state.remote = [bobWithCamera]
  const asked = server({ canModerate: true, blocked: [{ user_id: 'carol', username: 'carol' }] })
  join()
  fireEvent.click(await screen.findByRole('button', { name: 'Turn off video for Bob' }))
  await waitFor(() => expect(asked).toContain('PUT /api/v1/channels/c1/video-restrictions/bob'))
  fireEvent.click(screen.getByRole('button', { name: 'Allow video for carol' }))
  await waitFor(() => expect(asked).toContain('DELETE /api/v1/channels/c1/video-restrictions/carol'))
})

it('gives no moderator controls to other members', async () => {
  state.remote = [bobWithCamera]
  const asked = server()
  join()
  await waitFor(() => expect(asked).toContain('GET /api/v1/channels/c1/video-restrictions'))
  expect(screen.queryByRole('button', { name: /Turn off video for/ })).not.toBeInTheDocument()
})

it('says when stopping someone\'s video did not reach the voice server', async () => {
  state.remote = [bobWithCamera]
  server({ canModerate: true, stopFails: true })
  join()
  fireEvent.click(await screen.findByRole('button', { name: 'Turn off video for Bob' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('voice server could not be reached')
})

it('disables the camera in a full room and says why', async () => {
  state.remote = [bobWithCamera]
  server({ videoLimit: 1 })
  join()
  const camera = await screen.findByRole('button', { name: 'Turn on camera' })
  await waitFor(() => expect(camera).toBeDisabled())
  expect(screen.getByText('This room has reached its limit of 1 video stream.')).toBeInTheDocument()
})

it('still lets you turn your own camera off in a full room, and frees the slot', async () => {
  state.cameraOn = true
  const track = {}
  state.camera.mockResolvedValueOnce({ track })
  server({ videoLimit: 1 })
  join()
  fireEvent.click(await screen.findByRole('button', { name: 'Turn off camera' }))
  await waitFor(() => expect(state.unpublish).toHaveBeenCalledWith(track))
})

it('tells you when the server takes your video away, and hides the button', async () => {
  server()
  join()
  await screen.findByRole('button', { name: 'Turn on camera' })
  // The button can appear before the room's listeners are attached: the permission hook's and the participant list's.
  await waitFor(() => expect(state.handlers.get('ParticipantPermissionsChanged')).toHaveLength(2))
  const me = state.local as { permissions: unknown }
  me.permissions = { canPublishSources: [2] }
  act(() => { state.handlers.get('ParticipantPermissionsChanged')?.forEach((handler) => handler(undefined, me)) })
  expect(await screen.findByText('Your camera and screen sharing were turned off by the server.')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Turn on camera' })).not.toBeInTheDocument()
})

it('has no WCAG 2.1 A/AA violations with moderator controls and a full room', async () => {
  state.remote = [bobWithCamera]
  server({ canModerate: true, blocked: [{ user_id: 'carol', username: 'carol' }], videoLimit: 1 })
  join()
  await screen.findByRole('button', { name: 'Allow video for carol' })
  const results = await axe.run(document.body, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] } })
  expect(results.violations.map(({ id, help }) => ({ id, help }))).toEqual([])
})
