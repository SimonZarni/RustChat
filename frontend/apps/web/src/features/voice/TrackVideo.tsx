import { useEffect, useRef } from 'react'
import type { Participant, Track } from 'livekit-client'

/** Shows a participant's published video track, or nothing while it is absent or muted. */
export function TrackVideo({ participant, source, label, className }: { participant: Participant; source: Track.Source; label: string; className: string }) {
  const element = useRef<HTMLVideoElement>(null)
  const publication = participant.getTrackPublication(source)
  const track = publication && !publication.isMuted ? publication.videoTrack : undefined
  useEffect(() => {
    const video = element.current
    if (!track || !video) return
    track.attach(video)
    return () => { track.detach(video) }
  }, [track])
  if (!track) return null
  return <video ref={element} className={className} autoPlay playsInline muted aria-label={label} />
}
