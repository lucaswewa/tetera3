// Checkpoint B's fifth step (P2.19): the lab's network. configs/lab.toml has the server listen on
// every IPv4 network the PC is on, `[network] address = "0.0.0.0"`, where every caller gives the
// token (P2.21, ADR-0033). The tests' servers stay on loopback, as every test's does: a server in
// a console that listens beyond it has Windows' firewall ask whether it may be reached, which
// changes the machine's settings, and that is the owner's to answer, in the script's part by hand
// at the laptop's own address. The token is asked for the same on loopback, `[network] token =
// true`, as P2.22's tests have it: a browser opening the app is asked for the token, and works
// once it is given, its live image, its status and a capture fetched with it; a call without it is
// refused, and one with a wrong one. By pointer, by keyboard alone, and the dialog's look in both
// themes, with axe on it and on each route the step opens. Each wait is for what the page shows,
// or for what the service says, never for a time.
import type { Page } from '@playwright/test'
import {
  API_PREFIX,
  FIRST_LOAD,
  RUN,
  THEMES,
  USE,
  away,
  axe,
  button,
  capturedName,
  devicesOf,
  expect,
  indicator,
  inTheme,
  live,
  part,
  shown,
  tableOf,
  tabLink,
  tabTo,
  tabs,
  test,
  type Service,
} from './harness.js'

/** The step's configuration. */
const CONFIG = 'lab.toml'

test.use({ ...USE, serviceDevices: devicesOf(CONFIG), serviceToken: true })

/** A token of the right length that isn't the service's. */
const WRONG = 'f'.repeat(32)

const signIn = (page: Page) =>
  page.getByRole('dialog', { name: 'Sign in to the microscope', exact: true })
const tokenField = (page: Page) => signIn(page).getByLabel('Token', { exact: true })

/** The dialog, as the app opens it on a microscope that asks for its token. */
async function asked(page: Page): Promise<void> {
  await expect(signIn(page)).toBeVisible(FIRST_LOAD)
  await expect(signIn(page)).toContainText(
    'The microscope is on the lab’s network, and asks this browser for its token.',
  )
  await expect(signIn(page)).toContainText('network\\token.txt')
  await expect(tokenField(page)).toBeFocused()
}

/** A call straight to the service, with `token` if given: its status code, and its challenge. */
async function called(service: Service, token?: string) {
  const answer = await fetch(`${service.url}${API_PREFIX}/status/status`, {
    headers: token === undefined ? {} : { authorization: `Bearer ${token}` },
  })
  return { status: answer.status, challenge: answer.headers.get('www-authenticate') }
}

/** Every call without the token refused, and one with a wrong one, as one with it is taken. */
async function refusedWithout(service: Service): Promise<void> {
  const refused = { status: 401, challenge: expect.stringMatching(/^Bearer\b/) }
  expect(await called(service)).toEqual(refused)
  expect(await called(service, WRONG)).toEqual(refused)
  expect((await called(service, service.token)).status).toBe(200)
}

/** The app working with the token: the live image, the status, then a capture kept. */
async function works(page: Page): Promise<void> {
  await expect(signIn(page)).toHaveCount(0)
  await shown(page, 'View')
  await live(page, 5, FIRST_LOAD)
  await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
}

test('configs/lab.toml listens on the lab’s network, where every caller gives the token', () => {
  const network = tableOf(CONFIG, 'network')
  expect(network.address).toBe('0.0.0.0')
  // Beyond loopback the token is always asked: `token = false` there is refused (P2.21).
  expect(network.token ?? true).toBe(true)
})

test('by pointer: asked for the token, refused without it, and working once it is given', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await test.step('5. A browser opening the app is asked for the token', async () => {
    await page.goto('/')
    await asked(page)
    await axe(page, '[role="dialog"]')
  })

  await test.step('5. A call without the token is refused, and one with a wrong one', async () => {
    await refusedWithout(service)
    await tokenField(page).fill(WRONG)
    await button(signIn(page), 'Sign in').click()
    await expect(signIn(page)).toContainText(
      'The microscope refused that token. Check it, and try again.',
    )
  })

  await test.step('5. Once the token is given, the app works', async () => {
    await tokenField(page).fill(service.token)
    await button(signIn(page), 'Sign in').click()
    await works(page)
    await axe(page)
    await tabLink(page, 'Control').click()
    await shown(page, 'Control')
    await button(part(page, 'Capture'), 'Capture').click()
    await capturedName(page)
    await axe(page)
    // Kept for the browser: opened again, it isn't asked.
    await page.reload()
    await shown(page, 'Control', FIRST_LOAD)
    await live(page, 3, FIRST_LOAD)
    await expect(signIn(page)).toHaveCount(0)
  })
})

test('by keyboard alone: asked for the token, refused without it, and working once it is given', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await page.goto('/')
  await asked(page)
  await refusedWithout(service)
  await page.keyboard.type(WRONG)
  await page.keyboard.press('Enter')
  await expect(signIn(page)).toContainText(
    'The microscope refused that token. Check it, and try again.',
  )
  await expect(tokenField(page)).toBeFocused()
  await page.keyboard.press('Control+A')
  await page.keyboard.type(service.token)
  await page.keyboard.press('Enter')
  await works(page)
  await tabs(page, 1)
  await shown(page, 'Control')
  await tabTo(page, button(part(page, 'Capture'), 'Capture'))
  await page.keyboard.press('Enter')
  await capturedName(page)
})

for (const theme of THEMES) {
  test(`the token asked for looks as its baseline in the ${theme} theme`, async ({
    page,
    service,
  }) => {
    expect(service.asksForToken).toBe(true)
    await inTheme(page, theme)
    await page.goto('/')
    await asked(page)
    await away(page)
    await expect(signIn(page)).toHaveScreenshot(`sign-in-${theme}.png`)
    await axe(page, '[role="dialog"]')
  })
}
