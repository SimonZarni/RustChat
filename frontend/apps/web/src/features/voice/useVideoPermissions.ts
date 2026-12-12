import { useCallback, useEffect, useRef, useState } from 'react'
import { RoomEvent, type Participant, type Room } from 'livekit-client'
import { sourceNames, videoPermissionNotice } from './mediaSources'
import type { VoiceToken } from './voiceTypes'

type Grant = { sources: string[]; videoLimit?: number }

/** What you may publish: as the token granted it, then as the server changes it. */
export function useVideoPermissions(room: Room | null) {
  const [grant, setGrant] = useState<Grant>({ sources: ['microphone'] })
  const [notice, setNotice] = useState('')
  const current = useRef(grant.sources)

  const applyToken = useCallback((token: VoiceToken) => {
    // A server that does not list sources is an older one that grants audio only.
    current.current = token.sources ?? ['microphone']
    setGrant({ sources: current.current, videoLimit: token.video_limit })
    setNotice('')
  }, [])

  useEffect(() => {
    if (!room) return
    const onChanged = (_previous: unknown, participant: Participant) => {
      const allowed = participant.permissions?.canPublishSources
      if (participant !== room.localParticipant || !allowed) return
      const sources = sourceNames(allowed)
      const message = videoPermissionNotice(current.current, sources)
      current.current = sources
      setGrant((previous) => ({ ...previous, sources }))
      if (message) setNotice(message)
    }
    room.on(RoomEvent.ParticipantPermissionsChanged, onChanged)
    return () => { room.off(RoomEvent.ParticipantPermissionsChanged, onChanged) }
  }, [room])

  return { sources: grant.sources, videoLimit: grant.videoLimit, notice, applyToken }
}
