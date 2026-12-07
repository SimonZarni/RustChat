import { useState } from 'react'
import { MemberPicker } from './MemberPicker'
import { MemberNotes } from './MemberNotes'
import { MemberHistory } from './MemberHistory'

type Subject = { id: string; username: string; status: 'member' | 'banned' | 'former' }
const statusSuffix = (member: Subject) => member.status === 'banned' ? ' (banned)' : member.status === 'former' ? ' (former member)' : ''

export function ModerationHistory({ communityId, currentUserId, onError }: { communityId: string; currentUserId: string; onError: (message: string) => void }) {
  const [selected, setSelected] = useState<Subject | null>(null)
  return <section className="manager-section"><h3>Member moderation history</h3>
    <MemberPicker<Subject> communityId={communityId} searchPath={`/api/v1/communities/${communityId}/moderation/members`} label="Find member for moderation history" selected={selected} onSelect={setSelected} describe={statusSuffix} />
    {selected && <div className="moderation-record" key={selected.id}>
      {selected.id !== currentUserId && <MemberNotes communityId={communityId} memberId={selected.id} onError={onError} />}
      <MemberHistory communityId={communityId} memberId={selected.id} onError={onError} />
    </div>}
  </section>
}
