import type { BlockedMember } from './useVideoModeration'

/** Shown to moderators: who cannot use video here, including people who have left. */
export function BlockedVideo({ members, onAllow }: { members: BlockedMember[]; onAllow: (userId: string) => void }) {
  if (members.length === 0) return null
  return (
    <section className="voice-blocked" aria-label="Video turned off">
      <h3>Video turned off</h3>
      <ul>
        {members.map((member) => (
          <li key={member.user_id}>
            <span>{member.username}</span>
            <button type="button" className="outline-button" aria-label={`Allow video for ${member.username}`} onClick={() => onAllow(member.user_id)}>Allow video</button>
          </li>
        ))}
      </ul>
    </section>
  )
}
