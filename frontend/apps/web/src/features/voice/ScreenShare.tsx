import { Track, type Participant } from 'livekit-client'
import { participantName } from './participantName'
import { TrackVideo } from './TrackVideo'

/** Other people's shared screens, large above the participant tiles. Your own share is not mirrored back. */
export function ScreenShareStage({ participants, local }: { participants: Participant[]; local: Participant }) {
  const sharers = participants.filter((participant) => participant !== local && participant.isScreenShareEnabled)
  return <>{sharers.map((participant) => (
    <figure className="voice-stage" key={participant.identity}>
      <TrackVideo participant={participant} source={Track.Source.ScreenShare} className="voice-screen" label={`${participantName(participant)} screen share`} />
      <figcaption>{participantName(participant)} is sharing their screen</figcaption>
    </figure>
  ))}</>
}

/** Always visible while you share, so a share is never left running unnoticed. */
export function SharingBar({ onStop }: { onStop: () => void }) {
  return (
    <div className="voice-sharing-bar" role="status">
      <span>You are sharing your screen. Everyone in this room can see it.</span>
      <button type="button" className="voice-leave-button" onClick={onStop}>Stop sharing</button>
    </div>
  )
}
