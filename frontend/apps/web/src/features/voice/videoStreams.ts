import { Track, type Participant } from 'livekit-client'

/** Camera and screen tracks one participant has published, muted or not: each holds a slot. */
export function publishedVideo(participant: Participant): number {
  return [Track.Source.Camera, Track.Source.ScreenShare].filter((source) => participant.getTrackPublication(source)).length
}

export function countVideoStreams(participants: Participant[]): number {
  return participants.reduce((total, participant) => total + publishedVideo(participant), 0)
}
