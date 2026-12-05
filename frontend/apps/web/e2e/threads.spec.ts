import AxeBuilder from '@axe-core/playwright'
import { expect, test, type Page } from '@playwright/test'

const now = '2026-11-30T10:00:00Z'
const community = { id: 'community-1', owner_id: 'user-2', name: 'Garden', description: '', member_count: 2, created_at: now }
const channel = { id: 'channel-1', community_id: 'community-1', conversation_id: 'channel-conv', category_id: null, channel_type: 'text', name: 'general', description: '', position: 0, read_only: false, created_at: now }
const root = { id: 'root-1', conversation_id: 'channel-conv', sender_id: 'user-2', sequence: 1, client_message_id: 'c1', content: 'Should we ship on Friday?', created_at: now, mentioned_user_ids: [], reply_count: 2, last_reply_at: now }
const replies = [
  { id: 'reply-2', conversation_id: 'channel-conv', sender_id: 'user-1', sequence: 2, client_message_id: 'c2', thread_root_id: 'root-1', content: 'Yes, once the tests pass', created_at: now, mentioned_user_ids: [] },
  { id: 'reply-3', conversation_id: 'channel-conv', sender_id: 'user-2', sequence: 3, client_message_id: 'c3', thread_root_id: 'root-1', content: 'Tests are green', created_at: now, mentioned_user_ids: [] },
]

async function mockWorkspace(page: Page, theme: string, distant = false, pinnedReply = false) {
  let pinned = distant || pinnedReply
  await page.route('**/api/v1/**', async (route) => {
    const path = new URL(route.request().url()).pathname
    const method = route.request().method()
    if (distant && path === '/api/v1/search/messages') return route.fulfill({ json: { results: [{ message_id: 'recent-2000', conversation_id: 'channel-conv', conversation_kind: 'group', conversation_name: null, channel: { id: 'channel-1', name: 'general', community_id: 'community-1', community_name: 'Garden' }, sequence: 2000, sender_id: 'user-2', sender_username: 'chattwo', created_at: now, edited_at: null, snippet: 'Most recent message' }], next_cursor: null } })
    if (distant && path === '/api/v1/conversations/channel-conv/messages') {
      const before = new URL(route.request().url()).searchParams.get('before_sequence')
      const recent = { ...root, id: 'recent-2000', sequence: 2000, content: 'Most recent message', reply_count: 0 }
      return route.fulfill({ json: { messages: before === '2' ? [root] : [recent], next_before: before ? null : 1900, thread_unread: {} } })
    }
    if (path === '/api/v1/conversations/channel-conv/pins') return route.fulfill({ json: { messages: pinned ? [pinnedReply ? replies[0] : root] : [] } })
    if (pinnedReply && path === '/api/v1/conversations/channel-conv/messages/root-1/thread' && new URL(route.request().url()).searchParams.has('before_sequence')) return route.fulfill({ json: { root, replies: [replies[0]], next_before: null, read_sequence: 0, unread_count: 1 } })
    if (path === '/api/v1/conversations/channel-conv/messages/root-1/pin') { pinned = method === 'PUT'; return route.fulfill({ status: 204 }) }
    const bodies: Record<string, unknown> = {
      '/api/v1/auth/me': { user: { id: 'user-1', username: 'chatone', created_at: now } },
      '/api/v1/conversations': { conversations: [] },
      '/api/v1/communities': { communities: [community] },
      '/api/v1/communities/community-1/channels': { channels: [channel] },
      '/api/v1/communities/community-1/categories': { categories: [] },
      '/api/v1/notifications': { notifications: [], unread_count: 0 },
      '/api/v1/voice-calls': { calls: [] },
      '/api/v1/conversations/channel-conv/members': { members: [{ id: 'user-1', username: 'chatone', created_at: now }, { id: 'user-2', username: 'chattwo', created_at: now }] },
      '/api/v1/conversations/channel-conv/messages': { messages: [root], next_before: null, thread_unread: { 'root-1': 1 } },
      '/api/v1/conversations/channel-conv/files': { files: [{ id: 'file-1', message_id: 'root-1', message_sequence: 1, thread_root_id: null, file_name: 'notes.txt', media_type: 'text/plain', byte_size: 1024, created_at: now }], next_before_sequence: null, next_before_id: null, used_bytes: 1024, quota_bytes: 2097152 },
      '/api/v1/conversations/channel-conv/messages/root-1/thread': { root, replies: [...replies].reverse(), next_before: null, read_sequence: 0, unread_count: 1 },
      '/api/v1/conversations/channel-conv/read-cursors': { cursors: [] },
      '/api/v1/conversations/channel-conv/delivery-cursors': { cursors: [] },
      '/api/v1/conversations/channel-conv/reactions': { reactions: [] },
      '/api/v1/conversations/channel-conv/voice-calls': { calls: [], next_cursor: null },
    }
    if (method === 'PUT') return route.fulfill({ json: { sequence: 3, cursor: { user_id: 'user-1', sequence: 1 } } })
    await route.fulfill({ json: bodies[path] ?? {} })
  })
  await page.routeWebSocket(/\/api\/v1\/realtime/, (socket) => { socket.onMessage(() => {}) })
  await page.addInitScript((value) => localStorage.setItem('rustchat-theme', value), theme)
}

test('shared files panel is accessible and opens the original message on phone and desktop', async ({ page }) => {
  await mockWorkspace(page, 'dark')
  await page.goto('/')
  await page.getByRole('button', { name: /Garden/ }).click()
  await page.getByRole('button', { name: /general/ }).click()
  for (const width of [320, 1280]) {
    await page.setViewportSize({ width, height: 800 })
    await page.getByRole('button', { name: 'Files', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: 'Shared files' })
    await expect(dialog.getByRole('button', { name: /notes.txt/ })).toBeVisible()
    const violations = await new AxeBuilder({ page }).include('[role="dialog"]').withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()
    expect(violations.violations).toEqual([])
    await dialog.getByRole('button', { name: /notes.txt/ }).click()
    await expect(dialog).toHaveCount(0)
  }
})

test('opens a distant pin directly and returns to recent messages', async ({ page }) => {
  await mockWorkspace(page, 'dark', true)
  await page.goto('/')
  await page.getByRole('button', { name: /Garden/ }).click()
  await page.getByRole('button', { name: /general/ }).click()
  await expect(page.getByText('Most recent message')).toBeVisible()
  await page.getByRole('button', { name: 'Pinned messages' }).click()
  const historyRequest = page.waitForRequest((request) => request.url().includes('/messages?before_sequence=2&limit=50'))
  await page.getByRole('dialog', { name: 'Pinned messages' }).getByRole('button', { name: /Should we ship/ }).click()
  await historyRequest
  await expect(page.locator('[data-message-id="root-1"]')).toHaveClass(/search-hit/)
  await expect(page.getByText('Most recent message')).toHaveCount(0)
  await expect(page.getByText('Viewing earlier messages')).toBeVisible()
  await page.getByRole('button', { name: 'Jump to latest' }).click()
  await expect(page.getByText('Most recent message')).toBeVisible()
  await expect(page.getByText('Viewing earlier messages')).toHaveCount(0)
})

test('opens a search result after viewing an older pinned message', async ({ page }) => {
  await mockWorkspace(page, 'dark', true)
  await page.goto('/')
  await page.getByRole('button', { name: /Garden/ }).click()
  await page.getByRole('button', { name: /general/ }).click()
  await page.getByRole('button', { name: 'Pinned messages' }).click()
  await page.getByRole('dialog', { name: 'Pinned messages' }).getByRole('button', { name: /Should we ship/ }).click()
  await expect(page.getByText('Viewing earlier messages')).toBeVisible()
  await page.getByRole('button', { name: 'Search messages' }).click()
  const search = page.getByRole('dialog', { name: 'Search messages' })
  await search.getByLabel('Search text').fill('recent')
  await search.getByRole('button', { name: /Most recent message/ }).click()
  await expect(page.locator('[data-message-id="recent-2000"]')).toHaveClass(/search-hit/)
  // Search now opens a bounded historical window even if the result happens to be recent.
  await expect(page.getByText('Viewing earlier messages')).toBeVisible()
  await page.getByRole('button', { name: 'Jump to latest' }).click()
  await expect(page.getByText('Viewing earlier messages')).toHaveCount(0)
})

test('opens a pinned thread reply and returns to the latest replies', async ({ page }) => {
  await mockWorkspace(page, 'dark', false, true)
  await page.goto('/')
  await page.getByRole('button', { name: /Garden/ }).click()
  await page.getByRole('button', { name: /general/ }).click()
  await page.getByRole('button', { name: 'Pinned messages' }).click()
  await page.getByRole('dialog', { name: 'Pinned messages' }).getByRole('button', { name: /once the tests pass/ }).click()
  const thread = page.locator('.thread-panel')
  await expect(thread.locator('[data-message-id="reply-2"]')).toHaveClass(/search-hit/)
  await expect(thread.getByText('Tests are green')).toHaveCount(0)
  await thread.getByRole('button', { name: 'Jump to latest' }).click()
  await expect(thread.getByText('Tests are green')).toBeVisible()
})

test('pins can be opened and removed with an accessible panel', async ({ page }) => {
  await mockWorkspace(page, 'dark')
  await page.setViewportSize({ width: 390, height: 800 })
  await page.goto('/')
  await page.getByRole('button', { name: /Garden/ }).click()
  await page.getByRole('button', { name: /general/ }).click()
  await page.getByText(root.content).click()
  await page.getByRole('button', { name: 'More actions' }).click()
  await page.getByRole('menuitem', { name: 'Pin message' }).click()
  await expect(page.getByRole('button', { name: 'Pinned messages' })).toContainText('1')
  await page.getByRole('button', { name: 'Pinned messages' }).click()
  const panel = page.getByRole('dialog', { name: 'Pinned messages' })
  await expect(panel.getByText(root.content)).toBeVisible()
  const box = await panel.boundingBox()
  expect(box).not.toBeNull()
  expect(box!.x).toBeGreaterThanOrEqual(0)
  expect(box!.x + box!.width).toBeLessThanOrEqual(390)
  const scan = await new AxeBuilder({ page }).include('.pinned-panel').withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()
  expect(scan.violations.map(({ id }) => id)).toEqual([])
  await panel.getByRole('button', { name: /Should we ship on Friday/ }).click()
  await expect(page.locator('[data-message-id="root-1"]')).toHaveClass(/search-hit/)
  await expect(page.getByRole('button', { name: 'Pinned messages' })).toBeFocused()
  await page.getByText(root.content).click()
  await page.getByRole('button', { name: 'More actions' }).click()
  await page.getByRole('menuitem', { name: 'Unpin message' }).click()
  await expect(page.getByRole('button', { name: 'Pinned messages' })).not.toContainText('1')
})

async function openThread(page: Page) {
  await page.goto('/')
  await page.getByRole('button', { name: /Garden/ }).click()
  await page.getByRole('button', { name: /general/ }).click()
  const summary = page.getByRole('button', { name: /2 replies/ })
  await expect(summary).toContainText('1 new')
  await summary.click()
  await expect(page.getByRole('heading', { name: 'Thread' })).toBeVisible()
  await expect(page.getByText('Tests are green')).toBeVisible()
}

for (const theme of ['light', 'dark']) {
  test(`thread panel is accessible, keyboard closable and fits the screen in the ${theme} theme`, async ({ page }) => {
    await mockWorkspace(page, theme)
    for (const viewport of [{ width: 390, height: 800 }, { width: 768, height: 900 }, { width: 1280, height: 800 }]) {
      await page.setViewportSize(viewport)
      await openThread(page)
      const panel = page.locator('.thread-panel')
      const box = await panel.boundingBox()
      expect(box).not.toBeNull()
      expect(box!.x).toBeGreaterThanOrEqual(-1)
      expect(box!.x + box!.width).toBeLessThanOrEqual(viewport.width + 1)
      expect(box!.y + box!.height).toBeLessThanOrEqual(viewport.height + 1)
      const scan = await new AxeBuilder({ page }).include('.thread-panel').withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()
      expect(scan.violations.map(({ id, nodes }) => ({ id, targets: nodes.map(({ target }) => target.join(' ')) }))).toEqual([])
      // Replies read oldest first, below the root.
      const text = await panel.innerText()
      expect(text.indexOf('Should we ship on Friday?')).toBeLessThan(text.indexOf('Yes, once the tests pass'))
      expect(text.indexOf('Yes, once the tests pass')).toBeLessThan(text.indexOf('Tests are green'))
      await page.keyboard.press('Escape')
      await expect(page.getByRole('heading', { name: 'Thread' })).toBeHidden()
      // Focus returns to the control that opened the thread.
      await expect(page.getByRole('button', { name: /2 replies/ })).toBeFocused()
    }
  })
}
