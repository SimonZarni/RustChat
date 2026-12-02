import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { VoiceRoomDialog } from './VoiceRoomDialog'

const controls = vi.hoisted(() => ({ connect: vi.fn(async () => {}), disconnect: vi.fn(), microphone: vi.fn(async (_enabled: boolean) => {}) }))
vi.mock('livekit-client', () => {
  class Room {
    localParticipant = { identity: 'me', name: 'Me', isSpeaking: false, isMicrophoneEnabled: false, connectionQuality: 'good', setMicrophoneEnabled: controls.microphone }
    remoteParticipants = new Map()
    connect = controls.connect
    disconnect = controls.disconnect
    on() { return this }
    off() { return this }
    getActiveDevice() { return '' }
  }
  return { Room, Participant: class {}, Track: { Kind: { Audio: 'audio' } }, RoomEvent: { ParticipantConnected: 'pc', ParticipantDisconnected: 'pd', ActiveSpeakersChanged: 'as', TrackSubscribed: 'ts', TrackUnsubscribed: 'tu', Reconnecting: 'rc', Reconnected: 'rd', Disconnected: 'dd', ConnectionQualityChanged: 'qc' } }
})

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.clearAllMocks(); controls.connect.mockReset().mockResolvedValue(undefined); controls.microphone.mockReset().mockResolvedValue(undefined) })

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
