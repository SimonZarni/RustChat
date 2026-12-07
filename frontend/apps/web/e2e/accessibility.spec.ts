import AxeBuilder from '@axe-core/playwright'
import { expect, test } from '@playwright/test'

test.beforeEach(async ({ page }) => {
  await page.route('**/api/v1/**', async (route) => {
    const path = new URL(route.request().url()).pathname
    if (route.request().method() === 'PUT' && path === '/api/v1/admin/users/user-2/suspension') {
      await route.fulfill({ json: { user: { id: 'user-2', username: 'bobby', created_at: '2026-11-14T00:00:00Z', is_instance_admin: false, deactivated_at: null, suspended_at: '2026-11-15T00:00:00Z', deleted_at: null } } })
      return
    }
    const bodies: Record<string, unknown> = {
      '/api/v1/auth/me': { user: { id: 'user-1', username: 'alice', created_at: '2026-11-15T00:00:00Z' } },
      '/api/v1/auth/profile': { profile: { id: 'user-1', username: 'alice', display_name: 'Alice', bio: '', updated_at: '2026-11-15T00:00:00Z' } },
      '/api/v1/conversations': { conversations: [] },
      '/api/v1/communities': { communities: [] },
      '/api/v1/notifications/dnd-schedule': { enabled: false, start_time: '22:00', end_time: '07:00', timezone: 'UTC', weekdays: [1, 2, 3, 4, 5, 6, 7] },
      '/api/v1/notifications/push-config': { enabled: false, public_key: null },
      '/api/v1/notifications': { notifications: [], unread_count: 0 },
      '/api/v1/friends': { users: [] },
      '/api/v1/friend-requests': { requests: [] },
      '/api/v1/blocks': { users: [] },
      '/api/v1/admin/users': { users: [
        { id: 'user-1', username: 'alice', created_at: '2026-11-15T00:00:00Z', is_instance_admin: true, deactivated_at: null, suspended_at: null, deleted_at: null },
        { id: 'user-2', username: 'bobby', created_at: '2026-11-14T00:00:00Z', is_instance_admin: false, deactivated_at: null, suspended_at: null, deleted_at: null },
      ] },
    }
    await route.fulfill({ json: bodies[path] ?? {} })
  })
  await page.routeWebSocket(/\/api\/v1\/realtime/, (socket) => {
    socket.onMessage(() => {})
  })
})

test('settings page and the bell fit and remain usable across viewport sizes', async ({ page }) => {
  test.setTimeout(90000)
  for (const viewport of [
    { width: 320, height: 568 }, { width: 390, height: 844 },
    { width: 768, height: 1024 }, { width: 1024, height: 600 },
    { width: 1280, height: 800 }, { width: 1920, height: 1080 },
  ]) {
    await page.setViewportSize(viewport)
    await page.goto('/')
    const trigger = page.getByRole('button', { name: 'Settings', exact: true })
    await trigger.click()
    const settings = page.getByRole('region', { name: 'Settings' })
    await expect(settings).toBeVisible()
    const bounds = await settings.boundingBox()
    expect(bounds).not.toBeNull()
    expect(bounds!.x).toBeGreaterThanOrEqual(0)
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(viewport.width + 1)
    expect(bounds!.height).toBeLessThanOrEqual(viewport.height + 1)
    await settings.getByRole('button', { name: /^Notifications/ }).click()
    await expect(settings.getByRole('heading', { level: 2, name: 'Notifications' })).toBeVisible()
    const content = settings.locator('.settings-content')
    expect(await content.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    const enable = settings.getByRole('button', { name: 'Enable background alerts' })
    await enable.scrollIntoViewIfNeeded()
    await expect(enable).toBeVisible()
    await enable.click()
    const status = settings.getByRole('status').filter({ hasText: 'Background alerts are not configured on this server' })
    await expect(status).toBeVisible()
    await status.scrollIntoViewIfNeeded()
    expect(await status.evaluate((element) => { const rect = element.getBoundingClientRect(); return element.contains(document.elementFromPoint(rect.left + 5, rect.top + 5)) })).toBe(true)
    await page.keyboard.press('Escape')
    await expect(settings).not.toBeVisible()
    await expect(trigger).toBeFocused()
    // The bell opens the inbox, and friends stay a dialog; both fit and return focus.
    for (const [buttonName, dialogName] of [['Notifications', 'Notifications'], ['Friends & blocked', 'Friends & blocked']]) {
      const entry = page.getByRole('button', { name: buttonName, exact: true })
      await entry.click()
      const panel = page.getByRole('dialog', { name: dialogName })
      await expect(panel).toBeVisible()
      const panelBounds = await panel.boundingBox()
      expect(panelBounds!.x).toBeGreaterThanOrEqual(0)
      expect(panelBounds!.y).toBeGreaterThanOrEqual(0)
      expect(panelBounds!.x + panelBounds!.width).toBeLessThanOrEqual(viewport.width + 1)
      expect(panelBounds!.y + panelBounds!.height).toBeLessThanOrEqual(viewport.height + 1)
      expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
      await page.keyboard.press('Escape')
      await expect(panel).not.toBeVisible()
      await expect(entry).toBeFocused()
    }
  }
})

test('voice dialog keeps its controls inside the panel at desktop and mobile widths', async ({ page }) => {
  test.setTimeout(90000)
  await page.route('**/api/v1/**', async (route) => {
    const path = new URL(route.request().url()).pathname
    if (path === '/api/v1/conversations') return route.fulfill({ json: { conversations: [{ id: 'dm-one', kind: 'direct', created_by: 'user-1', created_at: '2026-11-15T00:00:00Z', members: ['user-1', 'user-2'] }] } })
    if (path === '/api/v1/conversations/dm-one/voice-calls') return route.fulfill({ json: route.request().method() === 'POST' ? { id: 'call-one' } : { calls: [] } })
    if (path === '/api/v1/conversations/dm-one/voice-token') return route.fulfill({ status: 503, json: {} })
    if (path.endsWith('/messages')) return route.fulfill({ json: { messages: [], next_before: null } })
    if (path.endsWith('/members/search')) return route.fulfill({ json: { members: [], next_cursor: null, can_manage_members: true } })
    if (path.endsWith('/members')) return route.fulfill({ json: { members: [] } })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return route.fulfill({ json: { cursors: [] } })
    return route.fallback()
  })
  for (const viewport of [{ width: 320, height: 568 }, { width: 390, height: 844 }, { width: 1024, height: 600 }, { width: 1920, height: 1080 }]) {
    await page.setViewportSize(viewport)
    await page.goto('/')
    await page.getByLabel('Conversations').getByRole('button').first().click()
    await page.getByRole('button', { name: 'Start voice call' }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toBeVisible()
    expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    const bounds = await dialog.boundingBox()
    expect(bounds!.x).toBeGreaterThanOrEqual(0)
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(viewport.width + 1)
    await dialog.locator('.voice-room').evaluate((element) => {
      const controls = document.createElement('div')
      controls.className = 'voice-controls'
      controls.innerHTML = '<button class="outline-button">Unmute microphone</button><button class="outline-button">Hold to talk</button><button class="voice-leave-button">Leave voice</button>'
      element.append(controls)
    })
    for (const button of await dialog.locator('.voice-controls button').all()) {
      const child = await button.boundingBox()
      expect(child!.x + child!.width).toBeLessThanOrEqual(bounds!.x + bounds!.width + 1)
    }
  }
})

test('core workspace and conversation dialog pass axe and keyboard focus checks', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Messages', exact: true })).toBeVisible()
  await expect(page.getByRole('main')).toBeVisible()
  await expect(page.getByRole('complementary')).toHaveCount(2)

  const workspaceScan = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
    .analyze()
  expect(workspaceScan.violations.map(({ id, nodes }) => ({
    id,
    targets: nodes.map(({ target }) => target.join(' ')),
  }))).toEqual([])

  const trigger = page.getByRole('button', { name: 'New conversation' }).first()
  await trigger.focus()
  await page.keyboard.press('Control+k')
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  const username = dialog.getByLabel('Username')
  await expect(username).toBeFocused()

  const close = dialog.getByRole('button', { name: 'Close' })
  await close.focus()
  await page.keyboard.press('Shift+Tab')
  await expect(dialog.getByRole('button', { name: 'Continue' })).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(close).toBeFocused()

  const dialogScan = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
    .analyze()
  expect(dialogScan.violations).toEqual([])

  await page.keyboard.press('Escape')
  await expect(dialog).not.toBeVisible()
  const focusAfterClose = await page.evaluate(() => ({
    active: document.activeElement?.outerHTML,
    visible: document.activeElement instanceof HTMLElement && Boolean(document.activeElement.offsetWidth),
  }))
  expect(focusAfterClose, 'focus should return to the dialog opener').toMatchObject({ active: await trigger.evaluate((element) => element.outerHTML), visible: true })
})

test('messaging workspace fits a narrow viewport without horizontal overflow', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Messages', exact: true })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
})

test('keyboard reaches workspace navigation, community join, settings, and admin controls', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Messages', exact: true })).toBeVisible()

  await page.keyboard.press('Tab')
  await expect(page.getByRole('button', { name: 'Sign out alice' })).toBeFocused()
  for (const name of ['Notifications', 'New conversation', 'Threads', 'Search messages', 'Friends & blocked']) {
    await page.keyboard.press('Tab')
    await expect(page.getByRole('button', { name }).first()).toBeFocused()
  }
  await page.keyboard.press('Tab')
  await expect(page.getByRole('button', { name: 'Create community' })).toBeFocused()
  await page.keyboard.press('Tab')
  const joinCommunity = page.getByRole('button', { name: 'Join community' })
  await expect(joinCommunity).toBeFocused()
  await page.keyboard.press('Enter')
  const joinDialog = page.getByRole('dialog')
  await expect(joinDialog.getByLabel('Invite code')).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(joinDialog).not.toBeVisible()
  await expect(joinCommunity).toBeFocused()

  const settingsButton = page.getByRole('button', { name: 'Settings', exact: true })
  await settingsButton.focus()
  await page.keyboard.press('Enter')
  const settings = page.getByRole('region', { name: 'Settings' })
  await expect(settings).toBeVisible()
  await expect(settings.getByRole('heading', { level: 1, name: 'Settings' })).toBeFocused()

  const appearance = settings.getByRole('button', { name: /^Appearance/ })
  await appearance.focus()
  await page.keyboard.press('Enter')
  await expect(page.getByLabel('Theme')).toBeVisible()

  const adminSection = settings.getByRole('button', { name: /^Instance administration/ })
  await adminSection.focus()
  await page.keyboard.press('Enter')
  const suspendBobby = page.getByRole('button', { name: 'Suspend bobby' })
  await expect(suspendBobby).toBeVisible()
  await suspendBobby.focus()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('button', { name: 'Restore bobby' })).toBeVisible()
})

test('browser workflow creates a conversation, sends a message, and creates a community channel', async ({ page }) => {
  const now = '2026-11-15T00:00:00Z'
  const conversationId = '019a0000-0000-7000-8000-000000000001'
  const communityId = '019a0000-0000-7000-8000-000000000002'
  const channelId = '019a0000-0000-7000-8000-000000000003'
  const channelConversationId = '019a0000-0000-7000-8000-000000000004'
  const conversations: Array<{ id: string; kind: 'direct' | 'group'; created_by: string; created_at: string; members: string[] }> = []
  const messages: Array<{ id: string; conversation_id: string; sender_id: string; sequence: number; client_message_id: string; content: string; created_at: string }> = []
  const communities: Array<{ id: string; owner_id: string; name: string; description: string; created_at: string; member_count: number }> = []
  const channels: Array<{ id: string; community_id: string; conversation_id: string; category_id: string | null; name: string; description: string; position: number; read_only: boolean; created_at: string }> = []
  // A message is only sent once its draft has synchronized, so the draft endpoint has to behave.
  let draft = { content: '', revision: 0 }

  await page.route('**/api/v1/**', async (route) => {
    const { pathname } = new URL(route.request().url())
    const method = route.request().method()
    if (pathname.endsWith('/draft')) {
      if (method === 'PUT') {
        const body = route.request().postDataJSON() as { content: string }
        draft = { content: body.content, revision: draft.revision + 1 }
      }
      await route.fulfill({ json: draft })
    } else if (pathname === '/api/v1/conversations' && method === 'GET') {
      await route.fulfill({ json: { conversations } })
    } else if (pathname === '/api/v1/conversations' && method === 'POST') {
      const conversation = { id: conversationId, kind: 'direct' as const, created_by: 'user-1', created_at: now, members: ['user-1', 'user-2'] }
      conversations.unshift(conversation)
      await route.fulfill({ status: 201, json: { conversation } })
    } else if (pathname === `/api/v1/conversations/${conversationId}/messages` && method === 'GET') {
      await route.fulfill({ json: { messages: [...messages], next_before: null } })
    } else if (pathname === `/api/v1/conversations/${conversationId}/messages` && method === 'POST') {
      const body = route.request().postDataJSON() as { client_message_id: string; content: string }
      const message = { id: '019a0000-0000-7000-8000-000000000005', conversation_id: conversationId, sender_id: 'user-1', sequence: 1, client_message_id: body.client_message_id, content: body.content, created_at: now }
      messages.push(message)
      draft = { content: '', revision: draft.revision + 1 }
      await route.fulfill({ status: 201, json: { message } })
    } else if (pathname === '/api/v1/communities' && method === 'GET') {
      await route.fulfill({ json: { communities } })
    } else if (pathname === '/api/v1/communities' && method === 'POST') {
      const body = route.request().postDataJSON() as { name: string }
      const community = { id: communityId, owner_id: 'user-1', name: body.name, description: '', created_at: now, member_count: 1 }
      communities.push(community)
      await route.fulfill({ status: 201, json: { community } })
    } else if (pathname === `/api/v1/communities/${communityId}/channels` && method === 'GET') {
      await route.fulfill({ json: { channels } })
    } else if (pathname === `/api/v1/communities/${communityId}/categories` && method === 'GET') {
      await route.fulfill({ json: { categories: [] } })
    } else if (pathname === `/api/v1/communities/${communityId}/channels` && method === 'POST') {
      const body = route.request().postDataJSON() as { name: string }
      const channel = { id: channelId, community_id: communityId, conversation_id: channelConversationId, category_id: null, name: body.name, description: '', position: 0, read_only: false, created_at: now }
      channels.push(channel)
      await route.fulfill({ status: 201, json: { channel } })
    } else if (/^\/api\/v1\/conversations\/[^/]+\/members$/.test(pathname) && method === 'GET') {
      await route.fulfill({ json: { members: [{ id: 'user-1', username: 'alice' }, { id: 'user-2', username: 'bobby' }] } })
    } else if (/^\/api\/v1\/conversations\/[^/]+\/(read-cursors|delivery-cursors)$/.test(pathname) && method === 'GET') {
      await route.fulfill({ json: { cursors: [] } })
    } else if (/^\/api\/v1\/conversations\/[^/]+\/read-cursor$/.test(pathname) && method === 'PUT') {
      await route.fulfill({ json: { cursor: { user_id: 'user-1', sequence: 1 } } })
    } else if (/^\/api\/v1\/conversations\/[^/]+\/messages$/.test(pathname) && method === 'GET') {
      await route.fulfill({ json: { messages: [], next_before: null } })
    } else {
      await route.fallback()
    }
  })

  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Messages', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'New conversation' }).first().click()
  const conversationDialog = page.getByRole('dialog')
  await conversationDialog.getByLabel('Username').fill('bobby')
  await conversationDialog.getByRole('button', { name: 'Continue' }).click()
  await expect(conversationDialog).not.toBeVisible()

  const composer = page.getByRole('textbox', { name: 'Write a message' })
  await composer.fill('Hello from the browser journey')
  await composer.press('Enter')
  // Scoped to the log: the same text sitting unsent in the composer must not count.
  await expect(page.getByRole('log').getByText('Hello from the browser journey')).toBeVisible()
  await expect(composer).toHaveValue('')

  // Message actions follow the pointer: shown on hover, hidden again once it leaves, even after a click.
  const toolbar = page.getByRole('group', { name: 'Message actions' }).last()
  await page.getByText('Hello from the browser journey').click()
  await page.mouse.move(5, 5)
  await expect(toolbar).toHaveCSS('opacity', '0')
  await page.getByText('Hello from the browser journey').hover()
  await expect(toolbar).toHaveCSS('opacity', '1')
  const messageLog = page.getByRole('log')
  await expect(messageLog).toHaveAttribute('aria-live', 'polite')
  await expect(messageLog).toHaveAttribute('aria-label', /Messages in/)
  const messageScan = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
    .analyze()
  expect(messageScan.violations.map(({ id, nodes }) => ({ id, targets: nodes.map(({ target }) => target.join(' ')) }))).toEqual([])

  await page.getByRole('button', { name: 'Create community' }).click()
  const communityDialog = page.getByRole('dialog')
  await communityDialog.getByLabel('Community name').fill('RustChat Study')
  await communityDialog.getByRole('button', { name: 'Create community' }).click()
  await expect(page.getByRole('button', { name: /RustChat Study/ })).toBeVisible()
  await page.getByRole('button', { name: 'Create channel' }).click()
  const channelDialog = page.getByRole('dialog')
  await channelDialog.getByLabel('Channel name').fill('general')
  await channelDialog.getByRole('button', { name: 'Create text channel' }).click()
  await expect(page.getByRole('button', { name: /general/ })).toBeVisible()
  const channelScan = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
    .analyze()
  expect(channelScan.violations.map(({ id, nodes }) => ({ id, targets: nodes.map(({ target }) => target.join(' ')) }))).toEqual([])
})

test('dark theme meets WCAG 2.1 A/AA contrast checks', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('rustchat-theme', 'dark'))
  await page.goto('/')
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
  const scan = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
    .analyze()
  expect(scan.violations.map(({ id, nodes }) => ({
    id,
    targets: nodes.map(({ target }) => target.join(' ')),
  }))).toEqual([])
})

for (const theme of ['light', 'dark']) {
  test(`conversation list with previews and unread badges meets WCAG contrast in ${theme} theme`, async ({ page }) => {
    const now = new Date().toISOString()
    const earlier = new Date(Date.now() - 2 * 86_400_000).toISOString()
    await page.addInitScript((value) => localStorage.setItem('rustchat-theme', value), theme)
    await page.route('**/api/v1/conversations?limit=100', (route) => route.fulfill({ json: { conversations: [
      { id: 'dm-one', kind: 'direct', created_by: 'user-2', created_at: earlier, members: ['user-1', 'user-2'], last_activity_at: earlier, unread_count: 4, last_message: { sender_id: 'user-2', sender_username: 'bobby', sequence: 9, created_at: now, text: 'lunch at noon?', has_attachments: false } },
      { id: 'group-one', kind: 'group', name: 'Team', created_by: 'user-1', created_at: earlier, members: ['user-1', 'user-2', 'user-3'], last_activity_at: earlier, unread_count: 100, last_message: { sender_id: 'user-3', sender_username: 'carol', sequence: 3, created_at: earlier, text: null, has_attachments: true } },
      { id: 'dm-two', kind: 'direct', created_by: 'user-1', created_at: earlier, members: ['user-1', 'user-4'], last_activity_at: now, unread_count: 0, last_message: null },
    ].sort((a, b) => b.last_activity_at.localeCompare(a.last_activity_at)) } }))
    // The most recent conversation opens automatically and never shows a badge.
    await page.goto('/')
    await expect(page.getByRole('img', { name: '4 unread messages' })).toBeVisible()
    await expect(page.getByRole('img', { name: '99+ unread messages' })).toBeVisible()
    await expect(page.getByText('carol: Sent an attachment')).toBeVisible()
    const scan = await new AxeBuilder({ page })
      .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
      .analyze()
    expect(scan.violations.map(({ id, nodes }) => ({
      id,
      targets: nodes.map(({ target }) => target.join(' ')),
    }))).toEqual([])
  })
}

for (const theme of ['light', 'dark']) {
  test(`settings page passes axe in the ${theme} theme`, async ({ page }) => {
    await page.addInitScript((value) => localStorage.setItem('rustchat-theme', value), theme)
    // Later routes win, so these give each settings section the data it loads when opened.
    await page.route('**/api/v1/auth/**', async (route, request) => {
      const { pathname } = new URL(request.url())
      const bodies: Record<string, unknown> = {
        '/api/v1/auth/sessions': { sessions: [{ id: 's1', created_at: '2026-11-15T00:00:00Z', expires_at: '2026-12-15T00:00:00Z', current: true }, { id: 's2', created_at: '2026-11-14T00:00:00Z', expires_at: '2026-12-14T00:00:00Z', current: false }] },
        '/api/v1/auth/privacy': { privacy: { discoverable: true, profile_visibility: 'everyone', presence_visible: true } },
        '/api/v1/auth/email': { email: { email: 'alice@example.test', verified: false } },
        '/api/v1/auth/mfa': { mfa: { available: true, enabled: false, recovery_codes_remaining: 0 } },
      }
      if (pathname in bodies) await route.fulfill({ json: bodies[pathname] })
      else await route.fallback()
    })
    for (const width of [390, 1280]) {
      await page.setViewportSize({ width, height: 800 })
      await page.goto('/')
      await page.getByRole('button', { name: 'Settings', exact: true }).click()
      const settings = page.getByRole('region', { name: 'Settings' })
      for (const section of ['Profile', 'Appearance', 'Notifications', 'Privacy', 'Security', 'Email', 'Two-step verification', 'Account', 'Instance administration']) {
        if (width <= 620 && !(await settings.getByRole('button', { name: /^Profile/ }).isVisible())) await settings.getByRole('button', { name: /All settings/ }).click()
        await settings.getByRole('button', { name: new RegExp(`^${section}`) }).click()
        await expect(settings.getByRole('heading', { level: 2, name: section })).toBeVisible()
        const scan = await new AxeBuilder({ page }).include('.settings-page').withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()
        expect(scan.violations.map(({ id, nodes }) => ({ section, id, targets: nodes.map(({ target }) => target.join(' ')) })), `${section} at ${width}px`).toEqual([])
      }
    }
  })
}

for (const theme of ['light', 'dark']) {
  test(`message search dialog passes axe, fits and returns focus in the ${theme} theme`, async ({ page }) => {
    await page.addInitScript((value) => localStorage.setItem('rustchat-theme', value), theme)
    const result = (id: string, snippet: string) => ({
      message_id: id, conversation_id: 'dm-1', conversation_kind: 'direct', conversation_name: null, channel: null, sequence: 3,
      sender_id: 'user-2', sender_username: 'bobby', created_at: '2026-11-15T10:30:00Z', edited_at: null, snippet,
    })
    await page.route('**/api/v1/search/messages**', (route) => route.fulfill({ json: {
      results: [
        result('m1', 'Lunch at the Harbour cafe tomorrow, then the harbour walk'),
        { ...result('m2', 'A very long unbroken snippet harbourharbourharbourharbourharbourharbourharbourharbourharbourharbourharbourharbourharbour'), channel: { id: 'c1', name: 'general', community_id: 'co', community_name: 'A community with a fairly long name' } },
      ],
      next_cursor: 'cursor-1',
    } }))
    for (const viewport of [{ width: 320, height: 568 }, { width: 390, height: 844 }, { width: 768, height: 1024 }, { width: 1280, height: 800 }]) {
      await page.setViewportSize(viewport)
      await page.goto('/')
      const trigger = page.getByRole('button', { name: 'Search messages', exact: true })
      await trigger.click()
      const dialog = page.getByRole('dialog', { name: 'Search messages' })
      await expect(dialog).toBeVisible()
      await expect(dialog.getByLabel('Search text')).toBeFocused()
      await dialog.getByLabel('Search text').fill('harbour')
      await expect(dialog.getByRole('list', { name: 'Search results' })).toBeVisible()
      await expect(dialog.getByRole('button', { name: 'Show more results' })).toBeVisible()
      await dialog.getByText('Filters').click()
      const bounds = await dialog.boundingBox()
      expect(bounds!.x, `dialog left at ${viewport.width}px`).toBeGreaterThanOrEqual(0)
      expect(bounds!.x + bounds!.width, `dialog right at ${viewport.width}px`).toBeLessThanOrEqual(viewport.width + 1)
      expect(bounds!.y + bounds!.height, `dialog bottom at ${viewport.width}px`).toBeLessThanOrEqual(viewport.height + 1)
      expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth + 1), `dialog overflows at ${viewport.width}px`).toBe(true)
      const scan = await new AxeBuilder({ page }).include('[role="dialog"]').withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()
      expect(scan.violations.map(({ id, nodes }) => ({ id, targets: nodes.map(({ target }) => target.join(' ')) })), `axe at ${viewport.width}px`).toEqual([])
      await page.keyboard.press('Escape')
      await expect(dialog).not.toBeVisible()
      await expect(trigger).toBeFocused()
    }
  })
}
