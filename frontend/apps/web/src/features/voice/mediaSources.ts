import type { MediaSourceName } from './voiceTypes'

/** LiveKit's numbers for track sources, as they appear in participant permissions. */
const SOURCE_NAMES: Record<number, MediaSourceName> = { 1: 'camera', 2: 'microphone', 3: 'screen_share' }

export function sourceNames(sources: readonly number[]): MediaSourceName[] {
  return sources.flatMap((source) => SOURCE_NAMES[source] ?? [])
}

const hasVideo = (sources: readonly string[]) => sources.includes('camera') || sources.includes('screen_share')

/** What to tell someone whose video permission changed while in the room, if anything. */
export function videoPermissionNotice(before: readonly string[], after: readonly string[]): string | null {
  if (hasVideo(before) && !hasVideo(after)) return 'Your camera and screen sharing were turned off by the server.'
  if (!hasVideo(before) && hasVideo(after)) return 'You can turn your camera on or share your screen again.'
  return null
}
