import AxeBuilder from '@axe-core/playwright'
import { expect, test, type Page } from '@playwright/test'

const WIDTHS = [320, 390, 768, 1280]

async function openConversation(page: Page, theme: string) {
  const now = new Date().toISOString()
  const message = (sequence: number, sender: string, content: string) => ({
    id: `m${sequence}`, conversation_id: 'dm', sender_id: sender, sequence, client_message_id: `c${sequence}`, content, created_at: now, mentioned_user_ids: [],
  })
  await page.route('**/api/v1/**', async (route) => {
    const path = new URL(route.request().url()).pathname
    const method = route.request().method()
    const bodies: Record<string, unknown> = {
      '/api/v1/auth/me': { user: { id: 'user-1', username: 'chatone', created_at: now } },
      '/api/v1/auth/profile': { profile: { id: 'user-1', username: 'chatone', display_name: 'chatone', bio: '', updated_at: now } },
      '/api/v1/conversations': { conversations: [{ id: 'dm', kind: 'direct', created_by: 'user-1', created_at: now, members: ['user-1', 'user-2'], last_activity_at: now, unread_count: 0, last_message: null }] },
      '/api/v1/conversations/dm/members': { members: [{ id: 'user-1', username: 'chatone', created_at: now }, { id: 'user-2', username: 'alice', created_at: now }, { id: 'user-3', username: 'albert', created_at: now }] },
      '/api/v1/conversations/dm/messages': { messages: [message(3, 'user-2', 'a newer message'), message(2, 'user-2', 'first unread message'), message(1, 'user-2', 'an old read message')], next_before: null },
      '/api/v1/conversations/dm/read-cursors': { cursors: [{ user_id: 'user-1', sequence: 1, updated_at: now }] },
      '/api/v1/conversations/dm/delivery-cursors': { cursors: [] },
      '/api/v1/conversations/dm/reactions': { reactions: [] },
      '/api/v1/conversations/dm/voice-calls': { calls: [], next_cursor: null },
      '/api/v1/communities': { communities: [] },
      '/api/v1/voice-calls': { calls: [] },
      '/api/v1/notifications': { notifications: [], unread_count: 0 },
    }
    if (method === 'PUT' && path.endsWith('/read-cursor')) return route.fulfill({ json: { cursor: { user_id: 'user-1', sequence: 3, updated_at: now } } })
    await route.fulfill({ json: bodies[path] ?? {} })
  })
  await page.routeWebSocket(/\/api\/v1\/realtime/, (socket) => { socket.onMessage(() => {}) })
  await page.addInitScript((value) => { localStorage.setItem('rustchat-theme', value); localStorage.removeItem('rustchat:recent-emoji') }, theme)
}

const axe = (page: Page, include: string) => new AxeBuilder({ page }).include(include).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()
const summarize = (scan: Awaited<ReturnType<typeof axe>>) => scan.violations.map(({ id, nodes }) => ({ id, targets: nodes.map(({ target }) => target.join(' ')) }))

for (const theme of ['light', 'dark']) {
  test.describe(`${theme} theme`, () => {
    test('mention suggestions are accessible, selectable by keyboard and fit the screen', async ({ page }) => {
      await openConversation(page, theme)
      for (const width of WIDTHS) {
        await page.setViewportSize({ width, height: 800 })
        await page.goto('/')
        if (width <= 620) await page.getByRole('button', { name: /alice|chattwo|Direct/ }).first().click()
        const box = page.getByLabel('Write a message')
        await box.click()
        await box.fill('hello @al')
        const list = page.getByRole('listbox', { name: 'Mention a member' })
        await expect(list).toBeVisible()
        await expect(list.getByRole('option')).toHaveCount(2)
        const bounds = await list.boundingBox()
        expect(bounds!.x, `left at ${width}px`).toBeGreaterThanOrEqual(0)
        expect(bounds!.x + bounds!.width, `right at ${width}px`).toBeLessThanOrEqual(width + 1)
        expect(summarize(await axe(page, '.message-composer')), `axe at ${width}px`).toEqual([])
        await page.keyboard.press('ArrowDown')
        await page.keyboard.press('Enter')
        await expect(box).toHaveValue('hello @alice ')
        await expect(list).toBeHidden()
      }
    })

    test('emoji picker is accessible, fits the screen, inserts and returns focus', async ({ page }) => {
      test.setTimeout(90000)
      await openConversation(page, theme)
      for (const width of WIDTHS) {
        await page.setViewportSize({ width, height: 800 })
        await page.goto('/')
        if (width <= 620) await page.getByRole('button', { name: /alice|chattwo|Direct/ }).first().click()
        const box = page.getByLabel('Write a message')
        await box.fill('great ')
        const toggle = page.getByRole('button', { name: 'Add emoji' })
        await toggle.click()
        const picker = page.getByRole('dialog', { name: 'Emoji picker' })
        await expect(picker).toBeVisible()
        await expect(picker.getByLabel('Search emoji')).toBeFocused()
        const bounds = await picker.boundingBox()
        expect(bounds!.x, `left at ${width}px`).toBeGreaterThanOrEqual(0)
        expect(bounds!.x + bounds!.width, `right at ${width}px`).toBeLessThanOrEqual(width + 1)
        expect(bounds!.y, `top at ${width}px`).toBeGreaterThanOrEqual(0)
        expect(summarize(await axe(page, '.emoji-picker')), `axe at ${width}px`).toEqual([])
        await picker.getByLabel('Search emoji').fill('thumbs')
        await picker.getByRole('button', { name: 'thumbs up' }).click()
        await expect(box).toHaveValue('great 👍')
        await expect(box).toBeFocused()
        await expect(picker).toBeHidden()
        await toggle.click()
        await page.keyboard.press('Escape')
        await expect(picker).toBeHidden()
        await expect(toggle).toBeFocused()
      }
    })

    test('the unread divider is shown, accessible and in view, and Mark unread is in the menu', async ({ page }) => {
      await openConversation(page, theme)
      await page.setViewportSize({ width: 1280, height: 800 })
      await page.goto('/')
      const divider = page.getByRole('separator', { name: 'New messages' })
      await expect(divider).toBeVisible()
      await expect(divider.locator('xpath=following-sibling::article[1]')).toContainText('first unread message')
      await expect(divider).toBeInViewport()
      const row = page.locator('article', { hasText: 'a newer message' })
      await row.hover()
      await row.getByRole('button', { name: 'More actions' }).click()
      await expect(page.getByRole('menuitem', { name: 'Mark unread from here' })).toBeFocused()
      expect(summarize(await axe(page, '.message-scroll')), 'axe on the message list').toEqual([])
    })

    test('dragging files over the page shows a drop target that goes away again', async ({ page }) => {
      await openConversation(page, theme)
      await page.setViewportSize({ width: 390, height: 844 })
      await page.goto('/')
      await page.getByRole('button', { name: /alice|chattwo|Direct/ }).first().click()
      await expect(page.getByLabel('Write a message')).toBeVisible()
      const dispatch = (type: string) => page.evaluate((eventType) => {
        const transfer = new DataTransfer()
        transfer.items.add(new File(['x'], 'photo.png', { type: 'image/png' }))
        document.body.dispatchEvent(new DragEvent(eventType, { dataTransfer: transfer, bubbles: true, cancelable: true }))
      }, type)
      await dispatch('dragenter')
      await expect(page.getByText('Drop files to attach')).toBeVisible()
      expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBeLessThanOrEqual(0)
      await dispatch('dragleave')
      await expect(page.getByText('Drop files to attach')).toBeHidden()
    })
  })
}
