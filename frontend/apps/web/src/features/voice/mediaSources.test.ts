import { expect, it } from 'vitest'
import { sourceNames, videoPermissionNotice } from './mediaSources'

it('names the sources LiveKit numbers and ignores the rest', () => {
  expect(sourceNames([2, 1, 3, 4, 0])).toEqual(['microphone', 'camera', 'screen_share'])
})

it('speaks up only when video is taken away or given back', () => {
  expect(videoPermissionNotice(['microphone', 'camera'], ['microphone'])).toMatch(/turned off by the server/)
  expect(videoPermissionNotice(['microphone'], ['microphone', 'screen_share'])).toMatch(/again/)
  expect(videoPermissionNotice(['microphone'], ['microphone'])).toBeNull()
  expect(videoPermissionNotice(['microphone', 'camera'], ['microphone', 'camera'])).toBeNull()
})
