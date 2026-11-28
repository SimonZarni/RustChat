import { describe, expect, it } from 'vitest'
import type { Conversation } from '../types'
import { activityLabel, byRecentActivity, previewLabel } from './format'

const base: Conversation = { id: 'a', kind: 'direct', created_by: 'me', created_at: '2026-01-01T00:00:00Z', members: ['me', 'ann'] }

describe('activityLabel', () => {
  const now = new Date(2026, 10, 28, 15, 0, 0)
  it('shows the time for today, then Yesterday, weekday and date', () => {
    expect(activityLabel(new Date(2026, 10, 28, 9, 5).toISOString(), now)).toMatch(/9:05/)
    expect(activityLabel(new Date(2026, 10, 27, 23, 59).toISOString(), now)).toBe('Yesterday')
    expect(activityLabel(new Date(2026, 10, 24, 12, 0).toISOString(), now)).toBe(new Intl.DateTimeFormat(undefined, { weekday: 'short' }).format(new Date(2026, 10, 24, 12, 0)))
    expect(activityLabel(new Date(2026, 9, 1, 12, 0).toISOString(), now)).toMatch(/Oct/)
    expect(activityLabel(new Date(2025, 9, 1, 12, 0).toISOString(), now)).toMatch(/2025/)
  })
  it('returns nothing for an invalid date', () => { expect(activityLabel('nonsense')).toBe('') })
})

describe('byRecentActivity', () => {
  it('sorts newest first, falling back to creation time and id', () => {
    const items = [
      { ...base, id: 'a', created_at: '2026-01-01T00:00:00Z' },
      { ...base, id: 'b', created_at: '2026-01-01T00:00:00Z' },
      { ...base, id: 'c', created_at: '2025-01-01T00:00:00Z', last_activity_at: '2026-06-01T00:00:00Z' },
    ]
    expect([...items].sort(byRecentActivity).map((item) => item.id)).toEqual(['c', 'b', 'a'])
  })
})

describe('previewLabel', () => {
  const message = { sender_id: 'ann', sender_username: 'ann', sequence: 1, created_at: '2026-01-01T00:00:00Z', text: 'hi', has_attachments: false }
  it('prefixes by sender only where it helps', () => {
    expect(previewLabel({ ...base, last_message: message }, 'me')).toBe('hi')
    expect(previewLabel({ ...base, kind: 'group', last_message: message }, 'me')).toBe('ann: hi')
    expect(previewLabel({ ...base, last_message: { ...message, sender_id: 'me' } }, 'me')).toBe('You: hi')
  })
  it('handles attachments and missing messages', () => {
    expect(previewLabel({ ...base, last_message: { ...message, text: null, has_attachments: true } }, 'me')).toBe('Sent an attachment')
    expect(previewLabel({ ...base, last_message: { ...message, text: null } }, 'me')).toBe('No messages yet')
    expect(previewLabel({ ...base, last_message: null }, 'me')).toBe('No messages yet')
    expect(previewLabel(base, 'me')).toBe('No messages yet')
  })
})
