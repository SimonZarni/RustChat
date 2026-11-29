import { describe, expect, it } from 'vitest'
import type { User } from '../../types'
import { findMentionQuery, insertMention, rankMembers } from './mentions'

const user = (username: string): User => ({ id: username, username, created_at: '2026-01-01T00:00:00Z' })

describe('findMentionQuery', () => {
  it('finds the name being typed at the caret', () => {
    expect(findMentionQuery('hi @al', 6)).toEqual({ start: 3, end: 6, query: 'al' })
    expect(findMentionQuery('@', 1)).toEqual({ start: 0, end: 1, query: '' })
    expect(findMentionQuery('line one\n@bo', 12)).toEqual({ start: 9, end: 12, query: 'bo' })
  })

  it('looks only at the text before the caret', () => {
    expect(findMentionQuery('hi @alice and more', 6)).toEqual({ start: 3, end: 6, query: 'al' })
  })

  it('ignores an @ inside a word and finished or absent mentions', () => {
    expect(findMentionQuery('mail me at bob@example', 22)).toBeNull()
    expect(findMentionQuery('hi @alice ', 10)).toBeNull()
    expect(findMentionQuery('no mention here', 5)).toBeNull()
    expect(findMentionQuery('a'.repeat(40) + ' @' + 'b'.repeat(33), 76)).toBeNull()
  })
})

describe('rankMembers', () => {
  const members = ['alice', 'albert', 'malik', 'bob', 'carol'].map(user)
  it('lists prefix matches first, then other matches, alphabetically', () => {
    expect(rankMembers('al', members).map((member) => member.username)).toEqual(['albert', 'alice', 'malik'])
    expect(rankMembers('AL', members)[0]?.username).toBe('albert')
  })
  it('offers everyone for an empty query, capped', () => {
    expect(rankMembers('', members, 3).map((member) => member.username)).toEqual(['albert', 'alice', 'bob'])
  })
  it('finds nothing for an unknown name', () => { expect(rankMembers('zz', members)).toEqual([]) })
})

describe('insertMention', () => {
  it('replaces the typed query, adds a space and puts the caret after it', () => {
    const mention = findMentionQuery('hi @al', 6)!
    expect(insertMention('hi @al', mention, 'alice')).toEqual({ text: 'hi @alice ', caret: 10 })
  })

  it('reuses a space that already follows instead of doubling it', () => {
    const mention = findMentionQuery('hi @al there', 6)!
    expect(insertMention('hi @al there', mention, 'alice')).toEqual({ text: 'hi @alice there', caret: 10 })
  })
})
