import type { ReactNode } from 'react'

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/** The snippet as text with every case-insensitive occurrence of `text` wrapped in `<mark>`. Never builds HTML. */
export function highlightMatches(snippet: string, text: string): ReactNode[] {
  const needle = text.trim()
  if (!needle) return [snippet]
  let pattern: RegExp
  try { pattern = new RegExp(escapeRegExp(needle), 'giu') } catch { return [snippet] }
  const parts: ReactNode[] = []
  let last = 0
  for (const match of snippet.matchAll(pattern)) {
    const start = match.index ?? 0
    if (match[0].length === 0) continue
    if (start > last) parts.push(snippet.slice(last, start))
    parts.push(<mark key={start}>{match[0]}</mark>)
    last = start + match[0].length
  }
  if (last < snippet.length) parts.push(snippet.slice(last))
  return parts.length > 0 ? parts : [snippet]
}
