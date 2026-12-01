import { expect, it } from 'vitest'
import { describeAuditEvent } from './describe'
it('explains a blocked message without showing its content', () => {
  expect(describeAuditEvent({ id: 'a', event_type: 'spam.message_blocked', actor: { id: 'u', username: 'alice' }, target: null, details: { reason: 'too many mentions in one message' }, created_at: '' })).toContain('alice was blocked: too many mentions')
})
