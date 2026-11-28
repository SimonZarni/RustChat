import { expect, test, type Page } from '@playwright/test'

const WIDTHS = [320, 360, 480, 600, 620, 621, 700, 850, 1024, 1280, 1920]
const MOBILE_MAX = 620

async function mockWorkspace(page: Page, theme: string) {
  const now = new Date().toISOString()
  await page.route('**/api/v1/**', async (route) => {
    const path = new URL(route.request().url()).pathname
    const bodies: Record<string, unknown> = {
      '/api/v1/auth/me': { user: { id: 'user-1', username: 'chatone', created_at: now } },
      '/api/v1/auth/profile': { profile: { id: 'user-1', username: 'chatone', display_name: 'chatone', bio: '', updated_at: now } },
      '/api/v1/conversations': { conversations: [{ id: 'dm', kind: 'direct', created_by: 'user-1', created_at: now, members: ['user-1', 'user-2'], last_activity_at: now, unread_count: 2, last_message: { sender_id: 'user-2', sender_username: 'chattwo', sequence: 2, created_at: now, text: 'a long preview that has to be truncated rather than widen the sidebar', has_attachments: false } }] },
      '/api/v1/conversations/dm/members': { members: [{ id: 'user-1', username: 'chatone', created_at: now }, { id: 'user-2', username: 'chattwo', created_at: now }] },
      '/api/v1/conversations/dm/messages': { messages: [
        { id: 'm1', conversation_id: 'dm', sender_id: 'user-2', sequence: 1, client_message_id: 'c1', content: 'Averyveryveryveryveryveryveryveryveryveryveryveryveryveryveryverylongwordwithoutspacesatall https://example.com/a/very/long/link/that/should/not/overflow/the/message/column/at/all', created_at: now, mentioned_user_ids: [] },
      ], next_before: null },
      '/api/v1/conversations/dm/reactions': { reactions: [] },
      '/api/v1/conversations/dm/voice-calls': { calls: [], next_cursor: null },
      '/api/v1/conversations/dm/read-cursors': { cursors: [] },
      '/api/v1/conversations/dm/delivery-cursors': { cursors: [] },
      '/api/v1/communities': { communities: [] },
      '/api/v1/voice-calls': { calls: [] },
      '/api/v1/notifications': { notifications: [], unread_count: 0 },
      '/api/v1/admin/users': { users: [] },
    }
    await route.fulfill({ json: bodies[path] ?? {} })
  })
  await page.routeWebSocket(/\/api\/v1\/realtime/, (socket) => { socket.onMessage(() => {}) })
  await page.addInitScript((value) => localStorage.setItem('rustchat-theme', value), theme)
}

for (const theme of ['light', 'dark']) {
  test(`layout never overflows or collapses from phone to monitor widths (${theme})`, async ({ page }) => {
    test.setTimeout(120_000)
    await mockWorkspace(page, theme)
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 800 })
      await page.goto('/')
      await expect(page.locator('.conversation-sidebar:visible, .chat-panel:visible').first()).toBeVisible()
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
      expect(overflow, `page scrolls horizontally at ${width}px`).toBeLessThanOrEqual(0)

      const sidebar = page.locator('.conversation-sidebar')
      if (width <= MOBILE_MAX) {
        // Phones show one pane at a time, and the visible pane must use the full width.
        const box = await sidebar.boundingBox()
        expect(box?.width ?? 0, `sidebar width at ${width}px`).toBeGreaterThanOrEqual(width - 1)
        await page.getByRole('button', { name: /chattwo/ }).first().click()
        const chat = await page.locator('.chat-panel').boundingBox()
        expect(chat?.width ?? 0, `chat width at ${width}px`).toBeGreaterThanOrEqual(width - 1)
        await expect(page.locator('.composer-hint')).toBeHidden()
        await page.getByRole('button', { name: 'Back to conversations' }).click()
      } else {
        const box = await sidebar.boundingBox()
        expect(box?.width ?? 0, `sidebar width at ${width}px`).toBeGreaterThanOrEqual(240)
        const chat = await page.locator('.chat-panel').boundingBox()
        expect(chat?.width ?? 0, `chat width at ${width}px`).toBeGreaterThanOrEqual(width * 0.4)
      }

      // The footer pop-ups must stay inside the sidebar (or the viewport on phones).
      await page.getByText('Appearance', { exact: true }).first().click()
      const panel = page.locator('.security-settings[open] > section')
      await expect(panel).toBeVisible()
      const panelBox = await panel.boundingBox()
      const limits = width <= MOBILE_MAX ? { left: 0, right: width } : await sidebar.boundingBox().then((box) => ({ left: box?.x ?? 0, right: (box?.x ?? 0) + (box?.width ?? 0) }))
      expect(panelBox?.x ?? -1, `panel left edge at ${width}px`).toBeGreaterThanOrEqual(limits.left - 1)
      expect((panelBox?.x ?? 0) + (panelBox?.width ?? 0), `panel right edge at ${width}px`).toBeLessThanOrEqual(limits.right + 1)
    }
  })
}
