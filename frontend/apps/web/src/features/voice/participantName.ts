import type { Participant } from 'livekit-client'

export function participantName(participant: Participant) { return participant.name || participant.identity }
