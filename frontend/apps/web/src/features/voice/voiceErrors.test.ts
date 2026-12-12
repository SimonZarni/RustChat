import { expect, it } from 'vitest'
import { cameraError, microphoneError, screenShareError } from './voiceErrors'

it('gives actionable guidance for common microphone failures', () => {
  expect(microphoneError({ name: 'NotAllowedError' })).toContain('browser and system settings')
  expect(microphoneError({ name: 'NotFoundError' })).toContain('No suitable microphone')
  expect(microphoneError({ name: 'NotReadableError' })).toContain('could not be started')
  expect(microphoneError(new Error('secret internal detail'))).not.toContain('secret internal detail')
})

it('gives actionable guidance for common camera failures without internal detail', () => {
  expect(cameraError({ name: 'NotAllowedError' })).toContain('Camera access is blocked')
  expect(cameraError({ name: 'NotFoundError' })).toContain('No suitable camera')
  expect(cameraError({ name: 'NotReadableError' })).toContain('Another program may be using it')
  expect(cameraError(new Error('secret internal detail'))).not.toContain('secret internal detail')
})

it('explains a cancelled or blocked screen share without internal detail', () => {
  expect(screenShareError({ name: 'NotAllowedError' })).toContain('cancelled or blocked')
  expect(screenShareError({ name: 'NotReadableError' })).toContain('could not be captured')
  expect(screenShareError(new Error('secret internal detail'))).not.toContain('secret internal detail')
})
