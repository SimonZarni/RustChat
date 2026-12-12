import axe from 'axe-core'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { VoiceRoomDialog } from './VoiceRoomDialog'

const controls = vi.hoisted(() => ({ connect: vi.fn(async () => {}), disconnect: vi.fn(), microphone: vi.fn(async (_enabled: boolean) => {}), camera: vi.fn(async (_enabled: boolean) => {}), screen: vi.fn(async (_enabled: boolean, _options?: unknown) => {}), cameraOn: false, sharing: false, remote: [] as unknown[], attach: vi.fn(), detach: vi.fn(), unpublish: vi.fn(async (_track: unknown) => {}), handlers: new Map<string, (...args: unknown[]) => void>() }))
vi.mock('livekit-client', () => {
  class Room {
    localParticipant = {
      identity: 'me', name: 'Me', isSpeaking: false, isMicrophoneEnabled: false, connectionQuality: 'good', setMicrophoneEnabled: controls.microphone,
      setCameraEnabled: controls.camera,
      unpublishTrack: controls.unpublish,
      setScreenShareEnabled: controls.screen,
      get isScreenShareEnabled() { return controls.sharing },
      get isCameraEnabled() { return controls.cameraOn },
      getTrackPublication: () => (controls.cameraOn ? { isMuted: false, videoTrack: { attach: controls.attach, detach: controls.detach } } : undefined),
    }
    get remoteParticipants() { return new Map(controls.remote.map((participant, index) => [String(index), participant])) }
    connect = controls.connect
    disconnect = controls.disconnect
    on(event: string, handler: (...args: unknown[]) => void) { controls.handlers.set(event, handler); return this }
    off() { return this }
    getActiveDevice() { return '' }
  }
  return { Room, Participant: class {}, Track: { Kind: { Audio: 'audio' }, Source: { Camera: 'camera', ScreenShare: 'screen_share' } }, RoomEvent: { ParticipantConnected: 'pc', ParticipantDisconnected: 'pd', ActiveSpeakersChanged: 'as', TrackSubscribed: 'ts', TrackUnsubscribed: 'tu', Reconnecting: 'rc', Reconnected: 'rd', Disconnected: 'dd', ConnectionQualityChanged: 'qc', TrackMuted: 'tm', TrackUnmuted: 'tum', LocalTrackPublished: 'ltp', LocalTrackUnpublished: 'ltu', TrackPublished: 'tp', TrackUnpublished: 'tup', ParticipantPermissionsChanged: 'ppc' } }
})

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.clearAllMocks(); controls.connect.mockReset().mockResolvedValue(undefined); controls.microphone.mockReset().mockResolvedValue(undefined); controls.camera.mockReset().mockResolvedValue(undefined); controls.cameraOn = false; controls.sharing = false; controls.remote = []; controls.screen.mockReset().mockResolvedValue(undefined) })

it('joins automatically after a call is accepted and shows the caller response', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    if (String(input).endsWith('/voice-token')) return new Response(JSON.stringify({ url: 'wss://voice.test', token: 'test', expires_at: 1 }), { status: 200 })
    return new Response(JSON.stringify({ pending: 0, accepted: 1, declined: 0, expired: false, ended: false }), { status: 200 })
  }))
  const onError = vi.fn()
  render(<VoiceRoomDialog target={{ title: 'Alice', tokenPath: '/voice-token', autoJoin: true, callId: 'call-1' }} onClose={() => {}} onError={onError} />)
  await waitFor(() => expect(controls.connect).toHaveBeenCalledWith('wss://voice.test', 'test'))
  expect(await screen.findByText('1 accepted the call')).toBeInTheDocument()
  expect(await screen.findByText('Me (you)')).toBeInTheDocument()
  expect(onError).not.toHaveBeenCalled()
})

it('explains an unreachable voice service without displaying internal errors', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ url: 'wss://voice.test', token: 'test', expires_at: 1 }), { status: 200 })))
  controls.connect.mockRejectedValueOnce(new Error('internal server detail'))
  render(<VoiceRoomDialog target={{ title: 'Alice', tokenPath: '/voice-token', autoJoin: true }} onClose={() => {}} onError={() => {}} />)
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not connect to the voice service')
  expect(screen.queryByText('internal server detail')).not.toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Join voice' })).toBeEnabled()
})

it('explains blocked microphone permission and preserves the muted state', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ url: 'wss://voice.test', token: 'test', expires_at: 1 }), { status: 200 })))
  controls.microphone.mockRejectedValueOnce(new DOMException('denied', 'NotAllowedError'))
  render(<VoiceRoomDialog target={{ title: 'Alice', tokenPath: '/voice-token', autoJoin: true }} onClose={() => {}} onError={() => {}} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Unmute microphone' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Microphone access is blocked')
  expect(screen.getByRole('button', { name: 'Unmute microphone' })).toBeInTheDocument()
})

it('shows the server response when voice is not configured', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ error: { message: 'Voice service is not configured on this server.' } }), { status: 503 })))
  render(<VoiceRoomDialog target={{ title: 'Alice', tokenPath: '/voice-token', autoJoin: true }} onClose={() => {}} onError={() => {}} />)
  expect(await screen.findByRole('alert')).toHaveTextContent('Voice service is not configured')
})

it('keeps a successful unmute when device enumeration fails', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ url: 'wss://voice.test', token: 'test', expires_at: 1 }), { status: 200 })))
  vi.stubGlobal('navigator', { mediaDevices: { enumerateDevices: vi.fn().mockRejectedValue(new Error('device enumeration unavailable')) } })
  render(<VoiceRoomDialog target={{ title: 'Alice', tokenPath: '/voice-token', autoJoin: true }} onClose={() => {}} onError={() => {}} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Unmute microphone' }))
  expect(await screen.findByRole('button', { name: 'Mute microphone' })).toBeInTheDocument()
  expect(screen.queryByRole('alert')).not.toBeInTheDocument()
})

const withSources = (sources?: string[]) => vi.fn(async () => new Response(JSON.stringify({ url: 'wss://voice.test', token: 'test', expires_at: 1, sources }), { status: 200 }))
const joinAutomatically = () => render(<VoiceRoomDialog target={{ title: 'Alice', tokenPath: '/voice-token', autoJoin: true }} onClose={() => {}} onError={() => {}} />)

it('offers no camera when the server does not grant it', async () => {
  vi.stubGlobal('fetch', withSources(['microphone']))
  joinAutomatically()
  await screen.findByRole('button', { name: 'Unmute microphone' })
  expect(screen.queryByRole('button', { name: /camera/i })).not.toBeInTheDocument()
})

it('offers no camera to a server that lists no sources', async () => {
  vi.stubGlobal('fetch', withSources(undefined))
  joinAutomatically()
  await screen.findByRole('button', { name: 'Unmute microphone' })
  expect(screen.queryByRole('button', { name: /camera/i })).not.toBeInTheDocument()
})

it('turns the camera on when it is granted', async () => {
  vi.stubGlobal('fetch', withSources(['microphone', 'camera']))
  joinAutomatically()
  fireEvent.click(await screen.findByRole('button', { name: 'Turn on camera' }))
  await waitFor(() => expect(controls.camera).toHaveBeenCalledWith(true))
  expect(screen.queryByRole('alert')).not.toBeInTheDocument()
})

it('shows the local camera in the participant tile and offers to turn it off', async () => {
  controls.cameraOn = true
  vi.stubGlobal('fetch', withSources(['microphone', 'camera']))
  joinAutomatically()
  expect(await screen.findByLabelText('Me camera')).toBeInTheDocument()
  expect(controls.attach).toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Turn off camera' }))
  await waitFor(() => expect(controls.camera).toHaveBeenCalledWith(false))
})

it('explains blocked camera permission and keeps the camera off', async () => {
  vi.stubGlobal('fetch', withSources(['microphone', 'camera']))
  controls.camera.mockRejectedValueOnce(new DOMException('denied', 'NotAllowedError'))
  joinAutomatically()
  fireEvent.click(await screen.findByRole('button', { name: 'Turn on camera' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Camera access is blocked')
  expect(screen.getByRole('button', { name: 'Turn on camera' })).toBeInTheDocument()
})

const screenCapture = () => vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia: vi.fn(), enumerateDevices: vi.fn().mockResolvedValue([]) } })

it('offers screen sharing only when it is granted and the browser can capture a screen', async () => {
  vi.stubGlobal('fetch', withSources(['microphone', 'screen_share']))
  joinAutomatically()
  await screen.findByRole('button', { name: 'Unmute microphone' })
  expect(screen.queryByRole('button', { name: 'Share screen' })).not.toBeInTheDocument()
  cleanup()
  screenCapture()
  vi.stubGlobal('fetch', withSources(['microphone']))
  joinAutomatically()
  await screen.findByRole('button', { name: 'Unmute microphone' })
  expect(screen.queryByRole('button', { name: 'Share screen' })).not.toBeInTheDocument()
})

it('starts a screen share without audio', async () => {
  screenCapture()
  vi.stubGlobal('fetch', withSources(['microphone', 'screen_share']))
  joinAutomatically()
  fireEvent.click(await screen.findByRole('button', { name: 'Share screen' }))
  await waitFor(() => expect(controls.screen).toHaveBeenCalledWith(true, { audio: false }))
})

it('shows a sharing bar with a stop button for as long as you share', async () => {
  controls.sharing = true
  screenCapture()
  vi.stubGlobal('fetch', withSources(['microphone', 'screen_share']))
  joinAutomatically()
  expect(await screen.findByText(/You are sharing your screen/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Stop sharing' }))
  await waitFor(() => expect(controls.screen).toHaveBeenCalledWith(false, { audio: false }))
})

it('explains a cancelled screen picker and keeps sharing off', async () => {
  screenCapture()
  vi.stubGlobal('fetch', withSources(['microphone', 'screen_share']))
  controls.screen.mockRejectedValueOnce(new DOMException('denied', 'NotAllowedError'))
  joinAutomatically()
  fireEvent.click(await screen.findByRole('button', { name: 'Share screen' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Screen sharing was cancelled or blocked')
  expect(screen.queryByText(/You are sharing your screen/)).not.toBeInTheDocument()
})

it('shows another participant\'s shared screen large, with who is sharing', async () => {
  const track = { attach: vi.fn(), detach: vi.fn() }
  controls.remote = [{ identity: 'bob', name: 'Bob', isSpeaking: false, isMicrophoneEnabled: true, isCameraEnabled: false, isScreenShareEnabled: true, getTrackPublication: (source: string) => (source === 'screen_share' ? { isMuted: false, videoTrack: track } : undefined) }]
  vi.stubGlobal('fetch', withSources(['microphone']))
  joinAutomatically()
  expect(await screen.findByLabelText('Bob screen share')).toBeInTheDocument()
  expect(screen.getByText('Bob is sharing their screen')).toBeInTheDocument()
  expect(track.attach).toHaveBeenCalled()
})

it('has no WCAG 2.1 A/AA violations while sharing, with a camera and another person\'s screen', async () => {
  const track = { attach: vi.fn(), detach: vi.fn() }
  controls.cameraOn = true
  controls.sharing = true
  controls.remote = [{ identity: 'bob', name: 'Bob', isSpeaking: false, isMicrophoneEnabled: true, isCameraEnabled: false, isScreenShareEnabled: true, getTrackPublication: (source: string) => (source === 'screen_share' ? { isMuted: false, videoTrack: track } : undefined) }]
  screenCapture()
  vi.stubGlobal('fetch', withSources(['microphone', 'camera', 'screen_share']))
  joinAutomatically()
  await screen.findByLabelText('Bob screen share')
  const results = await axe.run(document.body, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] } })
  expect(results.violations.map(({ id, help, nodes }) => ({ id, help, targets: nodes.map((node) => node.target) }))).toEqual([])
})
