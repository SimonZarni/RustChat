import { expect, test } from '@playwright/test'
import { randomUUID } from 'node:crypto'

test('production CSP permits login, messaging and realtime', async ({ page, request, baseURL }) => {
  test.skip(!process.env.E2E_BASE_URL, 'Requires an explicitly selected, disposable production-served stack')
  test.setTimeout(60_000)
  const suffix = randomUUID().replaceAll('-', '').slice(0, 12)
  const username = `csp_${suffix}`
  const peer = `peer_${suffix}`
  const password = 'temporary test password 123'
  const origin = new URL(baseURL!).origin
  for (const name of [username, peer]) {
    const response = await request.post('/api/v1/auth/register', { headers: { Origin: origin }, data: { username: name, password } })
    expect(response.status()).toBe(201)
  }
  const violations: string[] = []
  page.on('console', (message) => { if (message.type() === 'error' && /content security policy|CSP violation/i.test(message.text())) violations.push(message.text()) })
  await page.addInitScript(() => {
    window.addEventListener('securitypolicyviolation', (event) => console.error(`CSP violation: ${event.violatedDirective}`))
  })
  let socketOpened = false
  page.on('websocket', (socket) => { if (new URL(socket.url()).pathname === '/api/v1/realtime') socketOpened = true })
  await page.goto('/')
  await page.getByLabel('Username').fill(username)
  await page.getByLabel('Password', { exact: true }).fill(password)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('heading', { name: 'Messages', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'New conversation', exact: true }).click()
  await page.getByRole('dialog').getByLabel('Username').fill(peer)
  await page.getByRole('dialog').getByRole('button', { name: 'Continue' }).click()
  const message = `CSP check ${suffix}`
  await page.getByLabel('Write a message').fill(message)
  await page.getByRole('button', { name: 'Send message' }).click()
  await expect(page.getByText(message, { exact: true })).toBeVisible()
  await expect.poll(() => socketOpened).toBe(true)
  await expect(page.locator('.connection-status')).toContainText('Live')
  expect(violations).toEqual([])
})
