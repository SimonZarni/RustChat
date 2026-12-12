import { Track, type Participant } from 'livekit-client'
import { participantName } from './participantName'
import { TrackVideo } from './TrackVideo'
import { publishedVideo } from './videoStreams'

function activity(participant: Participant) {
  if (participant.isSpeaking) return 'Speaking'
  if (participant.isScreenShareEnabled) return 'Sharing screen'
  if (participant.isCameraEnabled) return participant.isMicrophoneEnabled ? 'Mic and camera on' : 'Camera on, muted'
  return participant.isMicrophoneEnabled ? 'Mic on' : 'Muted'
}

type Props = { participants: Participant[]; local: Participant; onStopVideo?: (userId: string) => void }

/** `onStopVideo` is given to moderators. */
export function VoiceParticipants({ participants, local, onStopVideo }: Props) {
  return (
    <div className="voice-participants" aria-live="polite">
      {participants.map((participant) => <div className={'voice-participant ' + (participant.isSpeaking ? 'speaking' : '')} key={participant.identity}>
        <TrackVideo participant={participant} source={Track.Source.Camera} className={'voice-video' + (participant === local ? ' local' : '')} label={`${participantName(participant)} camera`} />
        <span className="voice-avatar">{participantName(participant).slice(0, 1).toUpperCase()}</span>
        <span>{participantName(participant)}{participant === local ? ' (you)' : ''}</span>
        <span className="voice-speaking">{activity(participant)}</span>
        {onStopVideo && participant !== local && publishedVideo(participant) > 0 && <button type="button" className="outline-button voice-stop-video" aria-label={`Turn off video for ${participantName(participant)}`} onClick={() => onStopVideo(participant.identity)}>Turn off video</button>}
      </div>)}
      {participants.length === 1 && <p className="muted">You are the first person here.</p>}
    </div>
  )
}
