import { useEffect, useRef } from 'react'
import { Track, type Participant } from 'livekit-client'

function participantName(participant: Participant) { return participant.name || participant.identity }

function VideoTile({ participant, local }: { participant: Participant; local: boolean }) {
  const element = useRef<HTMLVideoElement>(null)
  const publication = participant.getTrackPublication(Track.Source.Camera)
  const track = publication && !publication.isMuted ? publication.videoTrack : undefined
  useEffect(() => {
    const video = element.current
    if (!track || !video) return
    track.attach(video)
    return () => { track.detach(video) }
  }, [track])
  if (!track) return null
  return <video ref={element} className={'voice-video' + (local ? ' local' : '')} autoPlay playsInline muted aria-label={`${participantName(participant)} camera`} />
}

function activity(participant: Participant) {
  if (participant.isSpeaking) return 'Speaking'
  if (participant.isCameraEnabled) return participant.isMicrophoneEnabled ? 'Mic and camera on' : 'Camera on, muted'
  return participant.isMicrophoneEnabled ? 'Mic on' : 'Muted'
}

export function VoiceParticipants({ participants, local }: { participants: Participant[]; local: Participant }) {
  return (
    <div className="voice-participants" aria-live="polite">
      {participants.map((participant) => <div className={'voice-participant ' + (participant.isSpeaking ? 'speaking' : '')} key={participant.identity}>
        <VideoTile participant={participant} local={participant === local} />
        <span className="voice-avatar">{participantName(participant).slice(0, 1).toUpperCase()}</span>
        <span>{participantName(participant)}{participant === local ? ' (you)' : ''}</span>
        <span className="voice-speaking">{activity(participant)}</span>
      </div>)}
      {participants.length === 1 && <p className="muted">You are the first person here.</p>}
    </div>
  )
}
