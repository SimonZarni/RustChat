import type { User } from '../../types'

export type MentionQuery = {
  /** Index of the `@` in the text. */
  start: number
  /** Index just after the typed name (the caret). */
  end: number
  /** What has been typed after the `@`. */
  query: string
}

/** The `@name` being typed at the caret, if any. An `@` inside a word (an email address) does not start a mention. */
export function findMentionQuery(text: string, caret: number): MentionQuery | null {
  const before = text.slice(0, caret)
  const match = /(?:^|[^A-Za-z0-9_])@([A-Za-z0-9_]{0,32})$/.exec(before)
  if (!match) return null
  const query = match[1] ?? ''
  return { start: caret - query.length - 1, end: caret, query }
}

/** Members whose name starts with the query first, then those that merely contain it; each group alphabetical. */
export function rankMembers(query: string, members: User[], limit = 6): User[] {
  const needle = query.toLowerCase()
  const byName = (a: User, b: User) => a.username.localeCompare(b.username)
  const starts = members.filter((member) => member.username.toLowerCase().startsWith(needle)).sort(byName)
  const contains = needle ? members.filter((member) => !member.username.toLowerCase().startsWith(needle) && member.username.toLowerCase().includes(needle)).sort(byName) : []
  return [...starts, ...contains].slice(0, limit)
}

/** The text with the typed `@query` replaced by `@username` followed by a space (reusing one that is already there) and the caret position to restore. */
export function insertMention(text: string, mention: MentionQuery, username: string): { text: string; caret: number } {
  const after = text.slice(mention.end)
  const needsSpace = !/^\s/.test(after)
  const inserted = `@${username}${needsSpace ? ' ' : ''}`
  return { text: text.slice(0, mention.start) + inserted + after, caret: mention.start + inserted.length + (needsSpace ? 0 : 1) }
}
