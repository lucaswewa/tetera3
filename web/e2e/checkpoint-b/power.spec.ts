// Checkpoint B's sixth step (P2.19): Power and the host's health, against the server with the
// simulated devices, as P2.18's tests have it; the script runs the step on the checkpoint's own
// server, whose actions are dry runs too, `[power] dry_run = true`. Every test's server makes each
// action a dry run (e2e/api/service.ts), which each run checks before it presses one: the tab says
// so, and each action, asked and confirmed, says what it would do, the commands it would run, and
// that it ran none. While a capture runs, held running by request as the script holds one, Reboot
// is refused, naming it, and goes past it only when forced. The status indicator shows the host
// beside the devices: on a test's server it is left unread, `TETERA_HOST_HEALTH=0`, as ADR-0032
// has every test's server, and says so; its disk, memory and GPU are read on the installed
// service, in the script's seventh step (P2.16's notes). By pointer, by keyboard alone, and the
// looks in both themes, with axe on the tab and on each dialog the step opens. Each wait is for
// what the page shows, or for what the service says, never for a time.
import { fileURLToPath } from 'node:url'
import type { Locator, Page } from '@playwright/test'
import {
  API_PREFIX,
  CHANGE,
  FIRST_LOAD,
  RUN,
  THEMES,
  USE,
  away,
  axe,
  begun,
  button,
  deviceLine,
  devicesOf,
  expect,
  indicator,
  inTheme,
  read,
  shown,
  statusDetails,
  tabLink,
  tabTo,
  tabs,
  test,
  view,
  write,
  type Service,
} from './harness.js'

/** The devices the step runs on: the simulated instrument's, as Checkpoint A's configuration has. */
const DEVICES = devicesOf('simulated.toml')

/**
 * The stylesheet applied while the status dialog's screenshot is taken: the live image hidden, as the
 * dialog's rounded corners are drawn over its frames, which change (P2.19's notes, "Under load"),
 * and the time the status last changed as wide whatever the date, as its mask is as wide as it
 * (P4.11's notes).
 */
const NO_LIVE_IMAGE = fileURLToPath(new URL('no-live-image.css', import.meta.url))

test.use({ ...USE, serviceDevices: DEVICES })

/** An action as the service lists it. */
interface Listed {
  action: 'restart_service' | 'reboot' | 'shutdown'
  commands: string[]
  unavailable?: string | null
}

/** The service's actions, checked to be dry runs, every one, before any is pressed. */
async function dryRuns(service: Service): Promise<Listed[]> {
  const listed = (await read(service, 'power', 'actions')) as {
    dry_run: boolean
    actions: Listed[]
  }
  expect(listed.dry_run, 'the service must make every power action a dry run').toBe(true)
  return listed.actions
}

/** The two actions the step asks and confirms, in the tab's words. */
const ASKED = [
  { action: 'reboot', ask: 'Reboot the PC…', question: 'Reboot the PC?', confirm: 'Reboot' },
  {
    action: 'shutdown',
    ask: 'Shut the PC down…',
    question: 'Shut the PC down?',
    confirm: 'Shut down',
  },
] as const
type Asked = (typeof ASKED)[number]

const card = (page: Page, action: string) => page.locator(`[data-action="${action}"]`)
const asking = (page: Page) => page.getByRole('dialog')
const DONE = 'Done as a dry run: the service logged the commands, and ran none.'

/** Power, shown, every action a dry run, and restarting the service unavailable here, saying why. */
async function powerShown(page: Page, listed: Listed[]): Promise<void> {
  await shown(page, 'Power')
  await expect(page.locator('[data-dry-server]')).toContainText('Every action here is a dry run')
  for (const one of listed) {
    await expect(card(page, one.action).locator('code')).toHaveText(one.commands)
  }
  const why = listed.find((one) => one.action === 'restart_service')?.unavailable
  expect(why, 'a server in a console isn’t the service, so it can’t restart it').toBeTruthy()
  await expect(card(page, 'restart_service').locator('[data-unavailable]')).toContainText(
    'Unavailable here.',
  )
}

/** The dialog asking to confirm `step`, saying it is a dry run, and the commands it would run. */
async function askedAsADryRun(page: Page, step: Asked, listed: Listed[]): Promise<void> {
  await expect(asking(page).getByRole('heading', { name: step.question })).toBeVisible()
  await expect(asking(page).locator('[data-dry-run]')).toHaveText(
    'A dry run: the service logs the commands, and runs none.',
  )
  await expect(asking(page).locator('code')).toHaveText(
    listed.find((one) => one.action === step.action)?.commands ?? [],
  )
}

/** `step` done as a dry run: its card says so, and the focus is back on what asked. */
async function doneAsADryRun(page: Page, step: Asked): Promise<void> {
  await expect(asking(page)).toBeHidden()
  await expect(card(page, step.action).locator('[data-outcome]')).toHaveText(DONE)
  await expect(card(page, step.action).locator('[data-ask]')).toBeFocused()
}

/** The burst the step holds running: a thousand frames, one a second, as the script's. */
const BURST = 'A burst for the Power tab'

/** A capture held running by request, until `cancel` is called: listed as a job once it is. */
async function captureRunning(service: Service): Promise<{ cancel: () => Promise<void> }> {
  await write(service, 'camera', 'max_fps', 1)
  const run = await begun(service, 'capture', 'run', { settings: { frames: 1000 }, title: BURST })
  const titles = async () =>
    ((await read(service, 'status', 'status')) as { jobs: { title: string }[] }).jobs.map(
      (job) => job.title,
    )
  await expect.poll(titles, CHANGE).toEqual([BURST])
  return {
    cancel: async () => {
      await fetch(`${service.url}${API_PREFIX}/action_invocations/${run.id}`, { method: 'DELETE' })
      await expect.poll(titles, CHANGE).toEqual([])
    },
  }
}

/** Reboot's card refusing it while the burst runs, naming it, and offering to force it. */
async function refusedForTheBurst(page: Page): Promise<Locator> {
  const refused = card(page, 'reboot').locator('[data-refused]')
  await expect(refused).toHaveAttribute('role', 'alert')
  await expect(refused).toContainText('Refused while a hardware job is under way')
  await expect(refused.locator('.text p')).toHaveText(
    new RegExp(
      `^Reboot is refused while a hardware job is queued or running: ${BURST} ` +
        '\\((queued|running), job [0-9a-f-]+\\)\\. Wait for it to end, cancel it, or force ' +
        'the action\\.$',
    ),
  )
  await expect(asking(page)).toHaveCount(0)
  return refused
}

/** The dialog for Reboot forced past the burst: forced, and still a dry run. */
async function forced(page: Page, listed: Listed[]): Promise<void> {
  await expect(asking(page).locator('[data-forced]')).toHaveText(
    'Forced: it runs although a hardware job is queued or running.',
  )
  await askedAsADryRun(page, ASKED[0], listed)
}

/** The status's details: the devices healthy, and the host beside them, unread here, saying why. */
async function hostBesideTheDevices(details: Locator): Promise<void> {
  for (const [role, kind] of Object.entries(DEVICES)) {
    await expect(deviceLine(details, role).locator('.kind')).toHaveText(kind, FIRST_LOAD)
    await expect(deviceLine(details, role).locator('.level')).toHaveText('Healthy')
  }
  const host = details.locator('[data-host]')
  await expect(host).toContainText('The microscope’s computer')
  await expect(host.locator('[data-host-unread]')).toHaveText(
    /^`TETERA_HOST_HEALTH` is `0`, as on the servers the tests start: the data root's disk, the memory and the GPU aren't checked\.$/,
  )
}

test('by pointer: Power’s actions, as dry runs, say what they would do, and are refused while a capture runs; the host beside the devices', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  const listed = await dryRuns(service)

  await test.step('6. The status indicator shows the host beside the devices', async () => {
    await page.goto('/')
    await shown(page, 'View', FIRST_LOAD)
    await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
    await indicator(page).click()
    await hostBesideTheDevices(statusDetails(page))
    await axe(page, '[role="dialog"]')
    await button(statusDetails(page), 'Close').click()
    await expect(statusDetails(page)).toBeHidden()
  })

  await test.step('6. Power’s actions, in a dry run, say what they would do', async () => {
    await tabLink(page, 'Power').click()
    await powerShown(page, listed)
    await axe(page)
    for (const step of ASKED) {
      await button(card(page, step.action), step.ask).click()
      await askedAsADryRun(page, step, listed)
      await axe(page, '[role="dialog"]')
      await button(asking(page), step.confirm).click()
      await doneAsADryRun(page, step)
    }
  })

  await test.step('6. They are refused while a capture runs', async () => {
    const burst = await captureRunning(service)
    try {
      await button(card(page, 'reboot'), ASKED[0].ask).click()
      const refused = await refusedForTheBurst(page)
      await axe(page)
      await button(refused, 'Force it').click()
      await forced(page, listed)
      await axe(page, '[role="dialog"]')
      await button(asking(page), ASKED[0].confirm).click()
      await doneAsADryRun(page, ASKED[0])
      await expect(refused).toHaveCount(0)
    } finally {
      await burst.cancel()
    }
  })
})

test('by keyboard alone: Power’s actions, as dry runs, say what they would do, and are refused while a capture runs; the host beside the devices', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  const listed = await dryRuns(service)

  await test.step('6. The status indicator shows the host beside the devices', async () => {
    await page.goto('/')
    await shown(page, 'View', FIRST_LOAD)
    await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
    await tabTo(page, indicator(page))
    await page.keyboard.press('Enter')
    await hostBesideTheDevices(statusDetails(page))
    await page.keyboard.press('Escape')
    await expect(statusDetails(page)).toBeHidden()
    await expect(indicator(page)).toBeFocused()
  })

  await test.step('6. Power’s actions, in a dry run, say what they would do', async () => {
    // From View, down the rail to its last tab.
    await tabTo(page, tabLink(page, 'View'), { back: true })
    await tabs(page, 9)
    await powerShown(page, listed)
    for (const step of ASKED) {
      await tabTo(page, button(card(page, step.action), step.ask))
      await page.keyboard.press('Enter')
      await askedAsADryRun(page, step, listed)
      await tabTo(page, button(asking(page), step.confirm))
      await page.keyboard.press('Enter')
      await doneAsADryRun(page, step)
    }
  })

  await test.step('6. They are refused while a capture runs', async () => {
    const burst = await captureRunning(service)
    try {
      await tabTo(page, button(card(page, 'reboot'), ASKED[0].ask), { back: true })
      await page.keyboard.press('Enter')
      const refused = await refusedForTheBurst(page)
      await tabTo(page, button(refused, 'Force it'))
      await page.keyboard.press('Enter')
      await forced(page, listed)
      await tabTo(page, button(asking(page), ASKED[0].confirm))
      await page.keyboard.press('Enter')
      await doneAsADryRun(page, ASKED[0])
      await expect(refused).toHaveCount(0)
    } finally {
      await burst.cancel()
    }
  })
})

for (const theme of THEMES) {
  test(`the host beside the devices, Reboot refused, and forced, look as their baselines in the ${theme} theme`, async ({
    page,
    service,
  }) => {
    test.setTimeout(RUN)
    const listed = await dryRuns(service)
    await inTheme(page, theme)
    await page.goto('/')
    await shown(page, 'View', FIRST_LOAD)
    await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
    await indicator(page).click()
    const details = statusDetails(page)
    await hostBesideTheDevices(details)
    await away(page)
    await expect(details).toHaveScreenshot(`status-host-${theme}.png`, {
      mask: [details.locator('.when')],
      stylePath: NO_LIVE_IMAGE,
    })
    await button(details, 'Close').click()

    await page.goto('/#/power')
    await powerShown(page, listed)
    const burst = await captureRunning(service)
    try {
      await button(card(page, 'reboot'), ASKED[0].ask).click()
      const refused = await refusedForTheBurst(page)
      await away(page)
      // The refusal names the burst's job by its ID, which each run makes anew: masked.
      await expect(view(page)).toHaveScreenshot(`power-refused-${theme}.png`, {
        mask: [refused.locator('.text p')],
      })
      await button(refused, 'Force it').click()
      await forced(page, listed)
      await away(page)
      // The seconds left change as the test runs: masked.
      await expect(asking(page)).toHaveScreenshot(`power-forced-${theme}.png`, {
        mask: [asking(page).locator('[data-left]')],
      })
      await axe(page, '[role="dialog"]')
      await page.keyboard.press('Escape')
      await expect(asking(page)).toBeHidden()
    } finally {
      await burst.cancel()
    }
  })
}
