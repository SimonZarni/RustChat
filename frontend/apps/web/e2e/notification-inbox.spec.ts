import AxeBuilder from '@axe-core/playwright'
import { expect, test } from '@playwright/test'

test('notification selection and filters are accessible on phone and desktop', async ({ page }) => {
  const now = '2026-12-06T00:00:00Z'
  const notification = { id: 'n1', kind: 'mention', actor_id: 'other', actor_username: 'alex', conversation_id: 'c', message_id: 'm', community_id: null, event_type: null, created_at: now, read_at: null }
  let selectedBody: unknown = null
  await page.route('**/api/v1/**', async (route) => {
    const url = new URL(route.request().url())
    if (url.pathname === '/api/v1/notifications/read-selected') { selectedBody = route.request().postDataJSON(); return route.fulfill({ status: 204 }) }
    const responses: Record<string, unknown> = {
      '/api/v1/auth/me': { user: { id: 'me', username: 'me', created_at: now } },
      '/api/v1/conversations': { conversations: [] },
      '/api/v1/communities': { communities: [] },
      '/api/v1/notifications': { notifications: [notification], unread_count: 1, next_cursor: null },
      '/api/v1/voice-calls': { calls: [] },
    }
    await route.fulfill({ json: responses[url.pathname] ?? {} })
  })
  await page.routeWebSocket(/\/api\/v1\/realtime/, (socket) => { socket.onMessage(() => {}) })
  await page.goto('/')
  for (const width of [320, 1280]) {
    await page.setViewportSize({ width, height: 800 })
    await page.getByRole('button', { name: /Notifications/ }).click()
    const dialog = page.getByRole('dialog', { name: 'Notifications' })
    await expect(dialog.getByLabel('Read status')).toBeVisible()
    await dialog.getByLabel('Read status').selectOption('unread')
    await dialog.getByLabel('Type').selectOption('mention')
    await dialog.getByRole('checkbox', { name: /alex/ }).check()
    const audit = await new AxeBuilder({ page }).include('[role="dialog"]').withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()
    expect(audit.violations).toEqual([])
    await dialog.getByRole('button', { name: 'Mark selected read (1)' }).click()
    await expect.poll(() => selectedBody).toEqual({ notification_ids: ['n1'] })
    await dialog.getByRole('button', { name: 'Close notifications' }).click()
    selectedBody = null
  }
})
