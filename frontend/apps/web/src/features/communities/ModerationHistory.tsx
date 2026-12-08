import { useEffect, useRef, useState } from 'react'
import { MemberPicker } from './MemberPicker'
import { MemberNotes } from './MemberNotes'
import { MemberHistory } from './MemberHistory'
import { RepeatOffenders } from './RepeatOffenders'
import { EscalationSuggestions } from './EscalationSuggestions'
import { statusSuffix, type Subject } from './moderationSubject'

export function ModerationHistory({ communityId, currentUserId, onError }: { communityId: string; currentUserId: string; onError: (message: string) => void }) {
  const [selected, setSelected] = useState<Subject | null>(null)
  // Choosing from the summary moves focus to the record, which can be far below the list.
  const [reviewing, setReviewing] = useState(0)
  const heading = useRef<HTMLHeadingElement | null>(null)
  useEffect(() => { if (reviewing) heading.current?.focus() }, [reviewing])
  const review = (member: Subject) => { setSelected(member); setReviewing((value) => value + 1) }
  return <section className="manager-section"><h3>Member moderation history</h3>
    <EscalationSuggestions communityId={communityId} onError={onError} onSelect={review} />
    <RepeatOffenders communityId={communityId} onError={onError} onSelect={review} />
    <MemberPicker<Subject> communityId={communityId} searchPath={`/api/v1/communities/${communityId}/moderation/members`} label="Find member for moderation history" selected={selected} onSelect={setSelected} describe={statusSuffix} />
    {selected && <div className="moderation-record" key={selected.id}>
      <h4 ref={heading} tabIndex={-1}>Record for {selected.username}</h4>
      {selected.id !== currentUserId && <MemberNotes communityId={communityId} memberId={selected.id} onError={onError} />}
      <MemberHistory communityId={communityId} memberId={selected.id} onError={onError} />
    </div>}
  </section>
}
