import { useEffect, useRef, useState } from 'react'
import { Dialog } from '../../components/Dialog'
import { api } from '../../lib/api'
import type { VoiceInvitation } from './useVoiceCalls'
import { screenCaptureSupported, useVoiceControls } from './useVoiceControls'
import { useVoiceRoom } from './useVoiceRoom'
import { VoiceButtons, VoiceDevices } from './VoiceControls'
import { ScreenShareStage, SharingBar } from './ScreenShare'
import { VoiceParticipants } from './VoiceParticipants'
import type { VoiceTarget } from './voiceTypes'

export type { VoiceTarget } from './voiceTypes'

type CallProgress = { pending: number; accepted: number; declined: number; expired: boolean; ended: boolean }

function useCallProgress(callId: string | undefined) {
  const [progress, setProgress] = useState<CallProgress | null>(null)
  useEffect(() => {
    if (!callId) return
    let alive = true
    const refresh = () => { void api<CallProgress>(`/api/v1/voice-calls/${callId}`).then((result) => { if (alive) setProgress(result) }).catch(() => {}) }
    refresh()
    const timer = window.setInterval(refresh, 3000)
    return () => { alive = false; window.clearInterval(timer) }
  }, [callId])
  return progress
}

function callStatus(progress: CallProgress | null) {
  if (!progress) return 'Calling…'
  if (progress.accepted > 0) return `${progress.accepted} accepted the call`
  if (progress.ended && progress.declined > 0) return 'Call declined'
  return progress.expired ? 'No answer' : 'Calling…'
}

type Props = { target: VoiceTarget; onClose: () => void; onError: (message: string) => void; incomingCalls?: VoiceInvitation[]; onDeclineCall?: (call: VoiceInvitation) => void }

export function VoiceRoomDialog({ target, onClose, onError, incomingCalls = [], onDeclineCall }: Props) {
  const audioOutput = useRef<HTMLDivElement>(null)
  const voice = useVoiceRoom(target, onError, audioOutput)
  const controls = useVoiceControls(voice.room, voice.setConnectionError)
  const progress = useCallProgress(target.callId)
  const [speakerVolume, setSpeakerVolume] = useState(1)
  const autoJoinStarted = useRef(false)
  const { room, connect } = voice

  useEffect(() => {
    if (target.autoJoin && !autoJoinStarted.current) { autoJoinStarted.current = true; void connect() }
  }, [target.autoJoin, connect])

  function close() { voice.leave(); onClose() }
  function changeVolume(value: number) { setSpeakerVolume(value); voice.setVolume(value) }

  return (
    <Dialog className="voice-dialog" titleId="voice-room-title" onClose={close}>
      <div className="voice-room">
        <p className="eyebrow">{target.tokenPath.includes('/conversations/') ? 'VOICE CALL' : 'VOICE CHANNEL'}</p>
        <h2 id="voice-room-title">{target.title}</h2>
        {incomingCalls.map((call) => <div key={call.id} role="status"><p>{call.caller_username} is calling. Leave this call to answer.</p><button type="button" onClick={() => onDeclineCall?.(call)}>Decline incoming call</button></div>)}
        {target.callId && <p role="status" className="voice-call-status">{callStatus(progress)}</p>}
        <p className="muted">{room ? `${voice.connectionStatus} · Connection quality: ${voice.connectionQuality.toLowerCase()}` : 'Join with your microphone muted. You can unmute when you are ready.'}</p>
        {!room ? (
          <button className="primary-button" disabled={voice.connecting} onClick={() => void connect()}>{voice.connecting ? 'Connecting…' : 'Join voice'}</button>
        ) : (
          <>
            {controls.sharing && <SharingBar onStop={() => void controls.toggleScreenShare()} />}
            <ScreenShareStage participants={voice.participants} local={room.localParticipant} />
            <VoiceParticipants participants={voice.participants} local={room.localParticipant} />
            <VoiceDevices controls={controls} volume={speakerVolume} onVolume={changeVolume} />
            <VoiceButtons controls={controls} canUseCamera={voice.sources.includes('camera')} canShareScreen={voice.sources.includes('screen_share') && screenCaptureSupported()} onLeave={close} />
          </>
        )}
        {voice.connectionError && <p className="inline-error" role="alert">{voice.connectionError}</p>}
        <div className="voice-audio-output" ref={audioOutput} aria-hidden="true" />
      </div>
    </Dialog>
  )
}
