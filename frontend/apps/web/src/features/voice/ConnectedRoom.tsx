import { useState } from 'react'
import type { Room } from 'livekit-client'
import { BlockedVideo } from './BlockedVideo'
import { ScreenShareStage, SharingBar } from './ScreenShare'
import { useVideoModeration } from './useVideoModeration'
import { screenCaptureSupported, useVoiceControls } from './useVoiceControls'
import type { useVoiceRoom } from './useVoiceRoom'
import { countVideoStreams } from './videoStreams'
import { VoiceButtons, VoiceDevices } from './VoiceControls'
import { VoiceParticipants } from './VoiceParticipants'

type Props = { voice: ReturnType<typeof useVoiceRoom>; room: Room; channelId?: string; onLeave: () => void }

/** Everything shown once you are in the room. */
export function ConnectedRoom({ voice, room, channelId, onLeave }: Props) {
  const controls = useVoiceControls(room, voice.setConnectionError)
  const roster = voice.participants.map((participant) => participant.identity).join(' ')
  const moderation = useVideoModeration(channelId, roster, voice.setConnectionError)
  const [speakerVolume, setSpeakerVolume] = useState(1)
  const limit = voice.videoLimit
  const full = limit !== undefined && countVideoStreams(voice.participants) >= limit

  function changeVolume(value: number) { setSpeakerVolume(value); voice.setVolume(value) }

  return (
    <>
      {controls.sharing && <SharingBar onStop={() => void controls.toggleScreenShare()} />}
      <ScreenShareStage participants={voice.participants} local={room.localParticipant} />
      <VoiceParticipants participants={voice.participants} local={room.localParticipant} onStopVideo={moderation.canModerate ? (userId) => void moderation.block(userId) : undefined} />
      <BlockedVideo members={moderation.blocked} onAllow={(userId) => void moderation.allow(userId)} />
      <VoiceDevices controls={controls} volume={speakerVolume} onVolume={changeVolume} />
      <p className="voice-notice" role="status">{voice.notice}</p>
      <VoiceButtons controls={controls} videoFull={full} canUseCamera={voice.sources.includes('camera')} canShareScreen={voice.sources.includes('screen_share') && screenCaptureSupported()} onLeave={onLeave} />
      {full && (voice.sources.includes('camera') || voice.sources.includes('screen_share')) && <p className="muted" id="voice-video-full">This room has reached its limit of {limit} video {limit === 1 ? 'stream' : 'streams'}.</p>}
    </>
  )
}
