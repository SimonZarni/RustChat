import { expect, it } from 'vitest'
import { microphoneError } from './voiceErrors'

it('gives actionable guidance for common microphone failures', () => {
  expect(microphoneError({ name: 'NotAllowedError' })).toContain('browser and system settings')
  expect(microphoneError({ name: 'NotFoundError' })).toContain('No suitable microphone')
  expect(microphoneError({ name: 'NotReadableError' })).toContain('could not be started')
  expect(microphoneError(new Error('secret internal detail'))).not.toContain('secret internal detail')
})
