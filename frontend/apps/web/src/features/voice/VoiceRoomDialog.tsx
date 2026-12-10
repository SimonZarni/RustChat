import { useCallback, useEffect, useRef, useState } from 'react'
import { Participant, Room, RoomEvent, Track } from 'livekit-client'
import { Dialog } from '../../components/Dialog'
import { api, errorMessage } from '../../lib/api'
import type { VoiceInvitation } from './useVoiceCalls'
import { microphoneError, voiceConnectionError } from './voiceErrors'

type VoiceToken = { url: string; token: string; expires_at: number }
export type VoiceTarget = { title: string; tokenPath: string; autoJoin?: boolean; callId?: string }

// eslint-disable-next-line max-lines-per-function -- predates the limit
export function VoiceRoomDialog({ target, onClose, onError, incomingCalls = [], onDeclineCall }: { target: VoiceTarget; onClose: () => void; onError: (message: string) => void; incomingCalls?: VoiceInvitation[]; onDeclineCall?: (call: VoiceInvitation) => void }) {
  const [room, setRoom] = useState<Room | null>(null)
  const [participants, setParticipants] = useState<Participant[]>([])
  const [devices, setDevices] = useState<MediaDeviceInfo[]>([])
  const [outputs, setOutputs] = useState<MediaDeviceInfo[]>([])
  const [activeDevice, setActiveDevice] = useState('')
  const [activeOutput, setActiveOutput] = useState('')
  const [speakerVolume, setSpeakerVolume] = useState(1)
  const [muted, setMuted] = useState(true)
  const [connecting, setConnecting] = useState(false)
  const [connectionError, setConnectionError] = useState('')
  const [connectionStatus, setConnectionStatus] = useState('Connected')
  const [connectionQuality, setConnectionQuality] = useState('Unknown')
  const [callProgress, setCallProgress] = useState<{ pending: number; accepted: number; declined: number; expired: boolean; ended: boolean } | null>(null)
  const audioRef = useRef<HTMLDivElement>(null)
  const autoJoinStarted = useRef(false)
  const mounted = useRef(true)

  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])

  useEffect(() => {
    if (!room) return
    const syncParticipants = () => setParticipants([room.localParticipant, ...room.remoteParticipants.values()])
    const onTrackSubscribed = (track: Parameters<RoomEventCallbacks['trackSubscribed']>[0]) => {
      if (track.kind !== Track.Kind.Audio || !audioRef.current) return
      const element = track.attach()
      element.autoplay = true
      element.volume = speakerVolume
      audioRef.current.append(element)
    }
    const onTrackUnsubscribed = (track: Parameters<RoomEventCallbacks['trackUnsubscribed']>[0]) => {
      track.detach().forEach((element) => element.remove())
    }
    const onReconnecting = () => setConnectionStatus('Reconnecting…')
    const onReconnected = () => { setConnectionStatus('Connected'); setConnectionError(''); setConnectionQuality(String(room.localParticipant.connectionQuality)) }
    const onDisconnected = () => { setConnectionStatus('Disconnected'); setConnectionError('Disconnected from voice. Leave voice and join again to retry.') }
    const onQualityChanged = (_quality: unknown, participant: Participant) => {
      if (participant === room.localParticipant) setConnectionQuality(String(participant.connectionQuality))
    }
    room.on(RoomEvent.ParticipantConnected, syncParticipants)
    room.on(RoomEvent.ParticipantDisconnected, syncParticipants)
    room.on(RoomEvent.ActiveSpeakersChanged, syncParticipants)
    room.on(RoomEvent.TrackSubscribed, onTrackSubscribed)
    room.on(RoomEvent.TrackUnsubscribed, onTrackUnsubscribed)
    room.on(RoomEvent.Reconnecting, onReconnecting)
    room.on(RoomEvent.Reconnected, onReconnected)
    room.on(RoomEvent.Disconnected, onDisconnected)
    room.on(RoomEvent.ConnectionQualityChanged, onQualityChanged)
    syncParticipants()
    return () => {
      room.off(RoomEvent.ParticipantConnected, syncParticipants)
      room.off(RoomEvent.ParticipantDisconnected, syncParticipants)
      room.off(RoomEvent.ActiveSpeakersChanged, syncParticipants)
      room.off(RoomEvent.TrackSubscribed, onTrackSubscribed)
      room.off(RoomEvent.TrackUnsubscribed, onTrackUnsubscribed)
      room.off(RoomEvent.Reconnecting, onReconnecting)
      room.off(RoomEvent.Reconnected, onReconnected)
      room.off(RoomEvent.Disconnected, onDisconnected)
      room.off(RoomEvent.ConnectionQualityChanged, onQualityChanged)
    }
  }, [room, speakerVolume])

  useEffect(() => () => { room?.disconnect() }, [room])

  const connect = useCallback(async () => {
    if (connecting || room) return
    setConnecting(true)
    setConnectionError('')
    let nextRoom: Room | null = null
    let duringConnection = false
    try {
      const credentials = await api<VoiceToken>(target.tokenPath, { method: 'POST' })
      if (!mounted.current) return
      nextRoom = new Room({ adaptiveStream: true, dynacast: true })
      duringConnection = true
      await nextRoom.connect(credentials.url, credentials.token)
      duringConnection = false
      if (!mounted.current) { nextRoom.disconnect(); return }
      setRoom(nextRoom)
      setConnectionStatus('Connected')
      setConnectionQuality(String(nextRoom.localParticipant.connectionQuality))
      try {
        const inputs = await navigator.mediaDevices.enumerateDevices()
        if (!mounted.current) { nextRoom.disconnect(); return }
        setDevices(inputs.filter((device) => device.kind === 'audioinput'))
        setOutputs(inputs.filter((device) => device.kind === 'audiooutput'))
        setActiveDevice(nextRoom.getActiveDevice('audioinput') ?? '')
        setActiveOutput(nextRoom.getActiveDevice('audiooutput') ?? '')
      } catch { /* Device labels are optional; the connected room remains usable. */ }
    } catch (cause) {
      nextRoom?.disconnect()
      if (!mounted.current) return
      const message = voiceConnectionError(cause, duringConnection)
      setConnectionError(message)
      onError(message)
    } finally { if (mounted.current) setConnecting(false) }
  }, [connecting, room, target.tokenPath, onError])

  useEffect(() => {
    if (target.autoJoin && !autoJoinStarted.current) { autoJoinStarted.current = true; void connect() }
  }, [target.autoJoin, connect])

  useEffect(() => {
    if (!target.callId) return
    let alive = true
    const refresh = () => { void api<NonNullable<typeof callProgress>>(`/api/v1/voice-calls/${target.callId}`).then((result) => { if (alive) setCallProgress(result) }).catch(() => {}) }
    refresh()
    const timer = window.setInterval(refresh, 3000)
    return () => { alive = false; window.clearInterval(timer) }
  }, [target.callId])

  async function toggleMicrophone() {
    if (!room) return
    try {
      await room.localParticipant.setMicrophoneEnabled(muted)
      setMuted(!muted)
      setConnectionError('')
      try {
        const inputs = await navigator.mediaDevices.enumerateDevices()
        setDevices(inputs.filter((device) => device.kind === 'audioinput'))
        setOutputs(inputs.filter((device) => device.kind === 'audiooutput'))
        setActiveDevice(room.getActiveDevice('audioinput') ?? '')
      } catch { /* A device-list failure does not undo a successful mute change. */ }
    } catch (cause) { setConnectionError(microphoneError(cause)) }
  }

  async function chooseOutput(deviceId: string) {
    if (!room) return
    try {
      await room.switchActiveDevice('audiooutput', deviceId)
      setActiveOutput(deviceId)
    } catch (cause) { setConnectionError(errorMessage(cause, 'Could not select speaker')) }
  }

  function setOutputVolume(value: number) {
    setSpeakerVolume(value)
    audioRef.current?.querySelectorAll('audio').forEach((element) => { element.volume = value })
  }

  async function pushToTalk(pressed: boolean) {
    if (!room) return
    try {
      await room.localParticipant.setMicrophoneEnabled(pressed)
      setMuted(!pressed)
      setConnectionError('')
    } catch (cause) { setConnectionError(microphoneError(cause)) }
  }

  async function chooseDevice(deviceId: string) {
    if (!room) return
    try {
      await room.switchActiveDevice('audioinput', deviceId)
      setActiveDevice(deviceId)
      setConnectionError('')
    } catch (cause) { setConnectionError(microphoneError(cause)) }
  }

  function close() {
    room?.disconnect()
    setRoom(null)
    onClose()
  }

  return (
    <Dialog className="voice-dialog" titleId="voice-room-title" onClose={close}>
      <div className="voice-room">
        <p className="eyebrow">VOICE CHANNEL</p>
        <h2 id="voice-room-title">{target.title}</h2>
        {incomingCalls.map((call) => <div key={call.id} role="status"><p>{call.caller_username} is calling. Leave this call to answer.</p><button type="button" onClick={() => onDeclineCall?.(call)}>Decline incoming call</button></div>)}
        {target.callId && <p role="status">{!callProgress ? 'Calling…' : callProgress.accepted > 0 ? `${callProgress.accepted} accepted the call` : callProgress.ended && callProgress.declined > 0 ? 'Call declined' : callProgress.expired ? 'No answer' : 'Calling…'}</p>}
        <p className="muted">{room ? `${connectionStatus} · Connection quality: ${connectionQuality.toLowerCase()}` : 'Join with your microphone muted. You can unmute when you are ready.'}</p>
        {!room ? (
          <button className="primary-button" disabled={connecting} onClick={() => void connect()}>{connecting ? 'Connecting…' : 'Join voice'}</button>
        ) : (
          <>
            <div className="voice-participants" aria-live="polite">
              {participants.map((participant) => <div className={'voice-participant ' + (participant.isSpeaking ? 'speaking' : '')} key={participant.identity}>
                <span className="voice-avatar">{(participant.name || participant.identity).slice(0, 1).toUpperCase()}</span>
                <span>{participant.name || participant.identity}{participant === room.localParticipant ? ' (you)' : ''}</span>
                <span className="voice-speaking">{participant.isSpeaking ? 'Speaking' : participant.isMicrophoneEnabled ? 'Mic on' : 'Muted'}</span>
              </div>)}
              {participants.length === 1 && <p className="muted">You are the first person here.</p>}
            </div>
            {devices.length > 0 && <label className="voice-device">Microphone
              <select value={activeDevice} onChange={(event) => void chooseDevice(event.target.value)}>
                {devices.map((device, index) => <option key={device.deviceId || index} value={device.deviceId}>{device.label || `Microphone ${index + 1}`}</option>)}
              </select>
            </label>}
            {outputs.length > 0 && <label className="voice-device">Speaker
              <select value={activeOutput} onChange={(event) => void chooseOutput(event.target.value)}>
                {outputs.map((device, index) => <option key={device.deviceId || index} value={device.deviceId}>{device.label || `Speaker ${index + 1}`}</option>)}
              </select>
            </label>}
            <label className="voice-device">Speaker volume
              <input aria-label="Speaker volume" type="range" min="0" max="1" step="0.05" value={speakerVolume} onChange={(event) => setOutputVolume(Number(event.target.value))} />
            </label>
            <div className="voice-controls">
              <button className="outline-button" onClick={() => void toggleMicrophone()}>{muted ? 'Unmute microphone' : 'Mute microphone'}</button>
              <button className="outline-button" onPointerDown={(event) => { event.preventDefault(); void pushToTalk(true) }} onPointerUp={() => void pushToTalk(false)} onPointerLeave={() => void pushToTalk(false)} onKeyDown={(event) => { if (event.key === ' ' || event.key === 'Enter') { event.preventDefault(); void pushToTalk(true) } }} onKeyUp={(event) => { if (event.key === ' ' || event.key === 'Enter') void pushToTalk(false) }}>Hold to talk</button>
              <button className="voice-leave-button" onClick={close}>Leave voice</button>
            </div>
          </>
        )}
        {connectionError && <p className="inline-error" role="alert">{connectionError}</p>}
        <div className="voice-audio-output" ref={audioRef} aria-hidden="true" />
      </div>
    </Dialog>
  )
}

type RoomEventCallbacks = {
  trackSubscribed: (track: import('livekit-client').Track, publication: import('livekit-client').TrackPublication, participant: Participant) => void
  trackUnsubscribed: (track: import('livekit-client').Track, publication: import('livekit-client').TrackPublication, participant: Participant) => void
}
