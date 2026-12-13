import { useCallback, useEffect, useRef, useState, type RefObject } from 'react'
import { Room, RoomEvent, Track, type Participant } from 'livekit-client'
import { api } from '../../lib/api'
import { useVideoPermissions } from './useVideoPermissions'
import { voiceConnectionError } from './voiceErrors'
import type { VoiceTarget, VoiceToken } from './voiceTypes'

/** Capture at 720p; LiveKit adapts what it sends to each viewer's bandwidth and tile size. */
const ROOM_OPTIONS = { adaptiveStream: true, dynacast: true, videoCaptureDefaults: { resolution: { width: 1280, height: 720, frameRate: 30 } } }

/** Events after which a tile may need to show or drop a video track, or a speaking marker. */
const PARTICIPANT_EVENTS = [
  RoomEvent.ParticipantConnected, RoomEvent.ParticipantDisconnected, RoomEvent.ActiveSpeakersChanged,
  RoomEvent.TrackMuted, RoomEvent.TrackUnmuted, RoomEvent.LocalTrackPublished, RoomEvent.LocalTrackUnpublished,
  RoomEvent.TrackPublished, RoomEvent.TrackUnpublished, RoomEvent.ParticipantPermissionsChanged,
] as const

type RoomView = {
  audioOutput: RefObject<HTMLDivElement | null>
  volume: RefObject<number>
  setParticipants: (participants: Participant[]) => void
  setStatus: (status: string) => void
  setQuality: (quality: string) => void
  setError: (message: string) => void
}

function bindRoomEvents(room: Room, view: RoomView): () => void {
  const sync = () => view.setParticipants([room.localParticipant, ...room.remoteParticipants.values()])
  const onSubscribed = (track: Track) => {
    if (track.kind === Track.Kind.Audio && view.audioOutput.current) {
      const element = track.attach()
      element.autoplay = true
      element.volume = view.volume.current
      view.audioOutput.current.append(element)
    }
    sync() // A video track shows in its participant's tile on the next render.
  }
  const onUnsubscribed = (track: Track) => { track.detach().forEach((element) => element.remove()); sync() }
  const onReconnecting = () => view.setStatus('Reconnecting…')
  const onReconnected = () => { view.setStatus('Connected'); view.setError(''); view.setQuality(String(room.localParticipant.connectionQuality)) }
  const onDisconnected = () => { view.setStatus('Disconnected'); view.setError('Disconnected from voice. Leave voice and join again to retry.') }
  const onQuality = (_quality: unknown, participant: Participant) => {
    if (participant === room.localParticipant) view.setQuality(String(participant.connectionQuality))
  }
  PARTICIPANT_EVENTS.forEach((event) => room.on(event, sync))
  room.on(RoomEvent.TrackSubscribed, onSubscribed)
  room.on(RoomEvent.TrackUnsubscribed, onUnsubscribed)
  room.on(RoomEvent.Reconnecting, onReconnecting)
  room.on(RoomEvent.Reconnected, onReconnected)
  room.on(RoomEvent.Disconnected, onDisconnected)
  room.on(RoomEvent.ConnectionQualityChanged, onQuality)
  sync()
  return () => {
    PARTICIPANT_EVENTS.forEach((event) => room.off(event, sync))
    room.off(RoomEvent.TrackSubscribed, onSubscribed)
    room.off(RoomEvent.TrackUnsubscribed, onUnsubscribed)
    room.off(RoomEvent.Reconnecting, onReconnecting)
    room.off(RoomEvent.Reconnected, onReconnected)
    room.off(RoomEvent.Disconnected, onDisconnected)
    room.off(RoomEvent.ConnectionQualityChanged, onQuality)
  }
}

/** Connects to the room named by the target and keeps its participants and status current. */
export function useVoiceRoom(target: VoiceTarget, onError: (message: string) => void, audioOutput: RefObject<HTMLDivElement | null>) {
  const [room, setRoom] = useState<Room | null>(null)
  const [participants, setParticipants] = useState<Participant[]>([])
  const [connecting, setConnecting] = useState(false)
  const [connectionError, setConnectionError] = useState('')
  const [connectionStatus, setConnectionStatus] = useState('Connected')
  const [connectionQuality, setConnectionQuality] = useState('Unknown')
  const volume = useRef(1)
  const mounted = useRef(true)

  const { sources, videoLimit, notice, applyToken } = useVideoPermissions(room)

  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])

  useEffect(() => {
    if (!room) return
    return bindRoomEvents(room, { audioOutput, volume, setParticipants, setStatus: setConnectionStatus, setQuality: setConnectionQuality, setError: setConnectionError })
  }, [room, audioOutput])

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
      nextRoom = new Room(ROOM_OPTIONS)
      duringConnection = true
      await nextRoom.connect(credentials.url, credentials.token)
      duringConnection = false
      if (!mounted.current) { nextRoom.disconnect(); return }
      applyToken(credentials)
      setRoom(nextRoom)
      setConnectionStatus('Connected')
      setConnectionQuality(String(nextRoom.localParticipant.connectionQuality))
    } catch (cause) {
      nextRoom?.disconnect()
      if (!mounted.current) return
      const message = voiceConnectionError(cause, duringConnection)
      setConnectionError(message)
      onError(message)
    } finally { if (mounted.current) setConnecting(false) }
  }, [connecting, room, target.tokenPath, onError, applyToken])

  const setVolume = useCallback((value: number) => {
    volume.current = value
    audioOutput.current?.querySelectorAll('audio').forEach((element) => { element.volume = value })
  }, [audioOutput])

  const leave = useCallback(() => { room?.disconnect(); setRoom(null) }, [room])

  return { room, participants, sources, videoLimit, notice, connecting, connectionError, setConnectionError, connectionStatus, connectionQuality, connect, leave, setVolume }
}
