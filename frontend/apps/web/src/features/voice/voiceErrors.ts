import { errorMessage } from '../../lib/api'

export function voiceConnectionError(cause: unknown, duringConnection: boolean): string {
  if (duringConnection) return 'Could not connect to the voice service. Check your connection and ask the server operator to check LiveKit, then try again.'
  return errorMessage(cause, 'Could not prepare voice. Please try again.')
}

export function microphoneError(cause: unknown): string {
  const name = typeof cause === 'object' && cause !== null && 'name' in cause && typeof cause.name === 'string' ? cause.name : ''
  if (name === 'NotAllowedError' || name === 'PermissionDeniedError' || name === 'SecurityError') return 'Microphone access is blocked. Allow microphone access in your browser and system settings, then try again.'
  if (name === 'NotFoundError' || name === 'DevicesNotFoundError' || name === 'OverconstrainedError') return 'No suitable microphone was found. Connect or select a microphone, then try again.'
  if (name === 'NotReadableError' || name === 'TrackStartError' || name === 'AbortError') return 'The microphone could not be started. Check that it is connected and available to this browser, then try again.'
  return 'Could not use the microphone. Check your device and browser permissions, then try again.'
}

export function cameraError(cause: unknown): string {
  const name = typeof cause === 'object' && cause !== null && 'name' in cause && typeof cause.name === 'string' ? cause.name : ''
  if (name === 'NotAllowedError' || name === 'PermissionDeniedError' || name === 'SecurityError') return 'Camera access is blocked. Allow camera access in your browser and system settings, then try again.'
  if (name === 'NotFoundError' || name === 'DevicesNotFoundError' || name === 'OverconstrainedError') return 'No suitable camera was found. Connect a camera, then try again.'
  if (name === 'NotReadableError' || name === 'TrackStartError' || name === 'AbortError') return 'The camera could not be started. Another program may be using it; close that program and try again.'
  return 'Could not use the camera. Check your device and browser permissions, then try again.'
}

/** Picking nothing in the browser's screen picker looks the same as being blocked. */
export function screenShareError(cause: unknown): string {
  const name = typeof cause === 'object' && cause !== null && 'name' in cause && typeof cause.name === 'string' ? cause.name : ''
  if (name === 'NotAllowedError' || name === 'PermissionDeniedError' || name === 'SecurityError') return 'Screen sharing was cancelled or blocked. Choose a screen or window to share, and allow screen recording for your browser in your system settings.'
  if (name === 'NotReadableError' || name === 'AbortError') return 'The screen could not be captured. Try sharing a different screen or window.'
  return 'Could not share your screen. Check your browser permissions, then try again.'
}
