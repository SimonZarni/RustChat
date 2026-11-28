import { cleanup, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { VoiceRoomDialog } from './VoiceRoomDialog'

const controls = vi.hoisted(() => ({ connect: vi.fn(async () => {}), disconnect: vi.fn() }))
vi.mock('livekit-client', () => {
  class Room {
    localParticipant = { identity: 'me', name: 'Me', isSpeaking: false, isMicrophoneEnabled: false, connectionQuality: 'good' }
    remoteParticipants = new Map()
    connect = controls.connect
    disconnect = controls.disconnect
    on() { return this }
    off() { return this }
    getActiveDevice() { return '' }
  }
  return { Room, Participant: class {}, Track: { Kind: { Audio: 'audio' } }, RoomEvent: { ParticipantConnected: 'pc', ParticipantDisconnected: 'pd', ActiveSpeakersChanged: 'as', TrackSubscribed: 'ts', TrackUnsubscribed: 'tu', Reconnecting: 'rc', Reconnected: 'rd', Disconnected: 'dd', ConnectionQualityChanged: 'qc' } }
})

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.clearAllMocks() })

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
