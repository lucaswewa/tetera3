// The Power tab in a browser (P2.18), against the service: tetera-server, whose power actions are
// dry runs on every test's server, `[power] dry_run = true`, and whose host is left unread
// (e2e/api/service.ts), so nothing here powers anything off. Each test checks that the service
// says every action is a dry run before it presses one. The tab lists each action as the service
// does, restarting unavailable as the server isn't the service; Reboot and Shut down, each
// confirmed in two steps, are logged as dry runs and run nothing; an action is refused while a
// capture runs, naming it, and forced past it. A restart's answers are made up by the test, as
// the installed service would give them, and the service is stopped and started again: the tab
// follows it away and back, until the new run answers. Then its look and its dialog's in both
// themes, the service's answers held still, with axe finding nothing on the tab or in the dialog.
import AxeBuilder from '@axe-core/playwright'
import type { Page, Request, Route } from '@playwright/test'
import { readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'

type Theme = 'light' | 'dark'

// The times the tab says in the reader's locale and zone: fixed, for the baselines.
test.use({ viewport: { width: 1280, height: 800 }, locale: 'en-GB', timezoneId: 'UTC' })

/** The simulated instrument's devices, as `configs/simulated.toml` names them. */
const SIMULATED = { stage: 'sim-stage', camera: 'sim-camera' }

/** How long a change of the service's may take to reach the page: a bound, never a wait. */
const CHANGE = 20_000

const JSON_TYPE = { 'Content-Type': 'application/json' }

/** An action as the service lists it. */
interface Listed {
  action: 'restart_service' | 'reboot' | 'shutdown'
  what: string
  commands: string[]
  unavailable?: string | null
}

/** The actions as the service lists them. */
interface Actions {
  dry_run: boolean
  confirm_within_s: number
  actions: Listed[]
}

/** A record of the service's log. */
interface Entry {
  seq: number
  level: string
  target: string
  message: string
  fields?: Record<string, string>
}

/** The Power tab, in `theme`, once its heading is shown. */
async function open(page: Page, theme: Theme = 'light') {
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/power')
  await expect(page.getByRole('heading', { level: 1, name: 'Power' })).toBeVisible()
}

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

const view = (page: Page) => page.locator('main .view')
const card = (page: Page, action: string) => page.locator(`[data-action="${action}"]`)
const asking = (page: Page) => page.getByRole('dialog')

/** The service's words as the tab says them: begun with a capital, and ended. */
const sentence = (text: string) => {
  const begun = text.charAt(0).toUpperCase() + text.slice(1)
  return /[.!?…]$/.test(begun) ? begun : `${begun}.`
}

/** What the service itself lists, read straight from it. */
async function actionsOf(service: Service): Promise<Actions> {
  const answer = await fetch(`${service.url}${API_PREFIX}/power/actions`)
  expect(answer.ok).toBe(true)
  return (await answer.json()) as Actions
}

/** The service's actions, checked to be dry runs, every one, before any is pressed. */
async function dryRunsOf(service: Service): Promise<Actions> {
  const listed = await actionsOf(service)
  expect(listed.dry_run, 'the service must make every power action a dry run').toBe(true)
  return listed
}

/**
 * Has the service log at info and above, and keep its log in a file: stopped, its configuration
 * changed, and started again, as P1.21's tests of the log do.
 */
async function verbose(service: Service) {
  await service.stop()
  const config = join(service.folder, 'tetera.toml')
  const text = await readFile(config, 'utf8')
  const changed = text.replace('filter = "warn"', 'filter = "info"')
  expect(changed).not.toBe(text)
  expect(changed).toContain('dry_run = true')
  await writeFile(config, changed)
  await service.restart()
}

/** The service's records at `level` or above that say `text`, oldest first. */
async function logged(service: Service, level: string, text: string): Promise<Entry[]> {
  const started = await fetch(`${service.url}${API_PREFIX}/logs/search`, {
    method: 'POST',
    headers: JSON_TYPE,
    body: JSON.stringify({ level, text, limit: 1000 }),
  })
  let record = (await started.json()) as { id: string; status: string; output?: unknown }
  await expect
    .poll(async () => {
      if (record.status === 'pending' || record.status === 'running') {
        const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${record.id}`)
        record = (await answer.json()) as typeof record
      }
      return record.status
    })
    .toBe('completed')
  return (record.output as { entries: Entry[] }).entries
}

/** Writes property `path`, under the API, straight to the service. */
async function write(service: Service, path: string, value: unknown) {
  const answer = await fetch(`${service.url}${API_PREFIX}/${path}`, {
    method: 'PUT',
    headers: JSON_TYPE,
    body: JSON.stringify(value),
  })
  expect(answer.ok, await answer.text()).toBe(true)
}

/** Invokes action `path`, under the API, straight on the service: its invocation's ID. */
async function invoke(service: Service, path: string, input: unknown): Promise<string> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${path}`, {
    method: 'POST',
    headers: JSON_TYPE,
    body: JSON.stringify(input),
  })
  expect(answer.status, await answer.clone().text()).toBe(201)
  return ((await answer.json()) as { id: string }).id
}

/** What the service says of its jobs. */
async function jobsOf(service: Service): Promise<{ title: string; state: string }[]> {
  const answer = await fetch(`${service.url}${API_PREFIX}/status/status`)
  return ((await answer.json()) as { jobs: { title: string; state: string }[] }).jobs
}

test('the tab lists each action as the service does, restarting unavailable here', async ({
  page,
  service,
}) => {
  const listed = await dryRunsOf(service)
  await open(page)
  await expect(page.locator('[data-action]')).toHaveCount(listed.actions.length)
  expect(listed.actions.map((one) => one.action)).toEqual(['restart_service', 'reboot', 'shutdown'])
  for (const one of listed.actions) {
    await expect(card(page, one.action)).toContainText(sentence(one.what))
    await expect(card(page, one.action).locator('code')).toHaveText(one.commands)
  }
  // The server runs in a console, not as the service, so restarting it is unavailable, and why.
  const why = listed.actions.find((one) => one.action === 'restart_service')?.unavailable
  expect(why).toBeTruthy()
  await expect(card(page, 'restart_service').locator('[data-unavailable]')).toHaveText(
    `Unavailable here. ${sentence(why ?? '')}`,
  )
  await expect(card(page, 'restart_service').locator('[data-ask]')).toBeDisabled()
  await expect(card(page, 'reboot').locator('[data-ask]')).toBeEnabled()
  await expect(card(page, 'shutdown').locator('[data-ask]')).toBeEnabled()
  // Every action is a dry run here, and the tab says so in place of the choice.
  await expect(page.locator('[data-dry-server]')).toContainText('Every action here is a dry run')
  await expect(page.getByRole('switch')).toHaveCount(0)
})

test('Reboot and Shut down, each confirmed, are logged as dry runs, and run nothing', async ({
  page,
  service,
}) => {
  await verbose(service)
  const listed = await dryRunsOf(service)
  await open(page)
  const steps = [
    { action: 'reboot', ask: 'Reboot the PC…', question: 'Reboot the PC?', confirm: 'Reboot' },
    {
      action: 'shutdown',
      ask: 'Shut the PC down…',
      question: 'Shut the PC down?',
      confirm: 'Shut down',
    },
  ] as const
  for (const step of steps) {
    const commands = listed.actions.find((one) => one.action === step.action)?.commands ?? []
    await card(page, step.action).getByRole('button', { name: step.ask }).click()
    await expect(asking(page)).toBeVisible()
    await expect(asking(page).getByRole('heading', { name: step.question })).toBeVisible()
    await expect(asking(page).locator('[data-dry-run]')).toHaveText(
      'A dry run: the service logs the commands, and runs none.',
    )
    await expect(asking(page).locator('code')).toHaveText(commands)
    await expect(asking(page).locator('[data-left]')).toHaveText(/^Confirm within \d+ seconds?\.$/)
    await asking(page).getByRole('button', { name: step.confirm, exact: true }).click()
    await expect(asking(page)).toBeHidden()
    await expect(card(page, step.action).locator('[data-outcome]')).toHaveText(
      'Done as a dry run: the service logged the commands, and ran none.',
    )
    await expect(card(page, step.action).locator('[data-ask]')).toBeFocused()
  }
  // The service logged each request and each command it would have run, and ran none.
  await expect
    .poll(async () =>
      (await logged(service, 'info', 'power: a dry run'))
        .map((entry) => [entry.fields?.action, entry.fields?.command])
        .filter(([action]) => action !== undefined),
    )
    .toEqual(
      steps.flatMap(({ action }) =>
        (listed.actions.find((one) => one.action === action)?.commands ?? []).map((command) => [
          action,
          command,
        ]),
      ),
    )
  const requested = await logged(service, 'info', 'requested; confirm within')
  expect(requested.map((entry) => [entry.message, entry.fields?.dry_run])).toEqual([
    ['power: reboot requested; confirm within 30 s', 'true'],
    ['power: shutdown requested; confirm within 30 s', 'true'],
  ])
  expect(await logged(service, 'warn', 'power: running')).toEqual([])
})

test.describe('with the simulated devices', () => {
  test.use({ serviceDevices: SIMULATED })

  test('an action is refused while a capture runs, naming it, and forced past it', async ({
    page,
    service,
  }) => {
    test.slow()
    await dryRunsOf(service)
    // A burst slow enough to run all through the test: a thousand frames, one a second.
    await write(service, 'camera/max_fps', 1)
    const title = 'A burst for the Power tab'
    const run = await invoke(service, 'capture/run', { settings: { frames: 1000 }, title })
    await expect.poll(async () => (await jobsOf(service)).map((job) => job.title)).toEqual([title])
    try {
      await open(page)
      await card(page, 'reboot').getByRole('button', { name: 'Reboot the PC…' }).click()
      const refused = card(page, 'reboot').locator('[data-refused]')
      await expect(refused).toHaveAttribute('role', 'alert')
      await expect(refused).toContainText('Refused while a hardware job is under way')
      await expect(refused.locator('.text p')).toHaveText(
        new RegExp(
          `^Reboot is refused while a hardware job is queued or running: ${title} ` +
            '\\((queued|running), job [0-9a-f-]+\\)\\. Wait for it to end, cancel it, or force ' +
            'the action\\.$',
        ),
      )
      await expect(asking(page)).toHaveCount(0)
      await refused.getByRole('button', { name: 'Force it' }).click()
      await expect(asking(page)).toBeVisible()
      await expect(asking(page).locator('[data-forced]')).toHaveText(
        'Forced: it runs although a hardware job is queued or running.',
      )
      await expect(asking(page).locator('[data-dry-run]')).toBeVisible()
      await asking(page).getByRole('button', { name: 'Reboot', exact: true }).click()
      await expect(card(page, 'reboot').locator('[data-outcome]')).toHaveText(
        'Done as a dry run: the service logged the commands, and ran none.',
      )
      await expect(refused).toHaveCount(0)
      await expect(card(page, 'reboot').locator('[data-ask]')).toBeFocused()
      // The service warned that it went past the capture, naming it, as it was asked and as it
      // was confirmed, and still ran nothing.
      const forced = expect.stringMatching(
        new RegExp(`^power: reboot forced while hardware jobs are queued or running: ${title} `),
      ) as unknown
      await expect
        .poll(async () =>
          (await logged(service, 'warn', 'forced while')).map((entry) => entry.message),
        )
        .toEqual([forced, forced])
      expect(await logged(service, 'warn', 'power: running')).toEqual([])
    } finally {
      await fetch(`${service.url}${API_PREFIX}/action_invocations/${run}`, { method: 'DELETE' })
    }
    await expect.poll(() => jobsOf(service), { timeout: CHANGE }).toEqual([])
  })
})

/** An invocation's record of `action` on `power`, completed with `output`, as teta-wot's. */
function completed(action: string, input: unknown, output: unknown) {
  const id = crypto.randomUUID()
  const href = `${API_PREFIX}/action_invocations/${id}`
  return {
    status: 'completed',
    id,
    action: `${API_PREFIX}/power/${action}`,
    href,
    timeRequested: '2026-12-23T09:00:00.000',
    timeStarted: '2026-12-23T09:00:00.010',
    timeCompleted: '2026-12-23T09:00:00.020',
    links: [
      { rel: 'self', href },
      { rel: 'output', href: `${href}/output` },
    ],
    input,
    output,
    log: [],
    error: null,
  }
}

/** An invocation's record of `action` on `power`, ended in error in the service's `words`. */
function refusedWith(action: string, input: unknown, words: string) {
  return {
    ...completed(action, input, null),
    status: 'error',
    error: { type: null, title: 'Error', status: 409, detail: words },
  }
}

/** The installed service's commands, as P2.16 lists them on Windows. */
const LISTED: Listed[] = [
  {
    action: 'restart_service',
    what: "Restarts Tetera's service: unfinished work is cancelled, and it is back in seconds",
    commands: [
      'C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoLogo -NoProfile ' +
        '-NonInteractive -Command "Restart-Service -Name Tetera -Force"',
    ],
    unavailable: null,
  },
  {
    action: 'reboot',
    what: 'Reboots the PC, and with it the service: unfinished work is cancelled',
    commands: ['C:\\Windows\\System32\\shutdown.exe /r /t 5 /d p:0:0 /c "Tetera: the PC restarts"'],
    unavailable: null,
  },
  {
    action: 'shutdown',
    what: 'Shuts the PC down: someone must switch it on again',
    commands: [
      'C:\\Windows\\System32\\shutdown.exe /s /t 5 /d p:0:0 /c "Tetera: the PC shuts down"',
    ],
    unavailable: null,
  },
]

/** The actions as the installed service lists them: none a dry run, restarting available. */
const INSTALLED: Actions = { dry_run: false, confirm_within_s: 30, actions: LISTED }

/** The input a request to the service gave. */
const inputOf = (request: Request) => request.postDataJSON() as Record<string, unknown>

/**
 * The page's power answered as the installed service would answer, by the test and never by the
 * service, which isn't asked: its actions; a request, refused for a capture if it is for one of
 * `refusing`; and a confirmation, which runs nothing, as no command is run here.
 */
async function answerAsInstalled(page: Page, refusing: readonly string[] = []) {
  await page.route(`**${API_PREFIX}/power/actions`, (route) => route.fulfill({ json: INSTALLED }))
  await page.route(`**${API_PREFIX}/power/request`, (route: Route) => {
    const input = inputOf(route.request())
    const action = String(input.action)
    if (refusing.includes(action)) {
      return route.fulfill({
        status: 201,
        json: refusedWith(
          'request',
          input,
          `busy: ${action} is refused while a hardware job is queued or running: Capture a ` +
            'stack (running, job 0193f3a2-0001-7000-8000-000000000001). Wait for it to end, ' +
            'cancel it, or force the action',
        ),
      })
    }
    const commands = LISTED.find((one) => one.action === action)?.commands ?? []
    const output = {
      token: `made-up-${action}`,
      action,
      dry_run: input.dry_run === true,
      commands,
      expires: '2026-12-23T09:00:30Z',
    }
    return route.fulfill({ status: 201, json: completed('request', input, output) })
  })
  await page.route(`**${API_PREFIX}/power/confirm`, (route: Route) => {
    const input = inputOf(route.request())
    const action = String(input.token).replace('made-up-', '')
    const commands = LISTED.find((one) => one.action === action)?.commands ?? []
    const restarts = action === 'restart_service'
    const output = {
      action,
      dry_run: !restarts,
      commands,
      output: restarts
        ? ['started as process 4242: the service `Tetera` stops, then starts again']
        : [],
    }
    return route.fulfill({ status: 201, json: completed('confirm', input, output) })
  })
}

/** When the service's run started, as its `system` Thing says. */
async function startedOf(service: Service): Promise<string> {
  const answer = await fetch(`${service.url}${API_PREFIX}/system/started`)
  return (await answer.json()) as string
}

test('a restart confirmed is followed as the service stops, and until a new run answers', async ({
  page,
  service,
}) => {
  test.slow()
  // The service's own power is never asked: its answers are the test's, as the installed
  // service's would be, and the service is stopped and started again by the test.
  await dryRunsOf(service)
  await answerAsInstalled(page)
  const before = await startedOf(service)
  await open(page)
  await card(page, 'restart_service').getByRole('button', { name: 'Restart the service…' }).click()
  await expect(
    asking(page).getByRole('heading', { name: 'Restart Tetera’s service?' }),
  ).toBeVisible()
  await expect(asking(page).locator('[data-dry-run]')).toHaveCount(0)
  await asking(page).getByRole('button', { name: 'Restart the service', exact: true }).click()
  const restart = card(page, 'restart_service')
  await expect(restart.locator('[data-outcome]')).toHaveText(
    'Confirmed: Tetera’s service stops, then starts again.',
  )
  await expect(restart.locator('[data-restart]')).toHaveText(
    'Tetera’s service restarts: the app comes back by itself once it answers again.',
  )
  await service.stop()
  await expect(restart.locator('[data-restart]')).toHaveText(
    'Tetera’s service is restarting. The app comes back by itself once it answers.',
    { timeout: CHANGE },
  )
  await service.restart()
  const after = await startedOf(service)
  expect(after).not.toBe(before)
  await expect(restart.locator('[data-restart]')).toHaveText(
    /^Tetera’s service is back: it started again at \d{1,2} \w{3} \d{4}, \d{2}:\d{2}:\d{2}\.$/,
    { timeout: CHANGE },
  )
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('the tab and its dialog look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await dryRunsOf(service)
      await answerAsInstalled(page, ['reboot'])
      await open(page, theme)
      await expect(card(page, 'shutdown').locator('code')).toHaveText(LISTED[2]?.commands ?? [])
      // A dry run asked, then a refusal for a capture, then a request to confirm.
      await page.getByRole('switch', { name: 'As a dry run' }).click()
      await expect(page.getByRole('switch', { name: 'As a dry run' })).toBeChecked()
      await card(page, 'reboot').getByRole('button', { name: 'Reboot the PC…' }).click()
      await expect(card(page, 'reboot').locator('[data-refused]')).toBeVisible()
      await card(page, 'shutdown').getByRole('button', { name: 'Shut the PC down…' }).click()
      await expect(asking(page).locator('[data-dry-run]')).toBeVisible()
      await page.mouse.move(1279, 799)
      // The seconds left change as the test runs: masked.
      await expect(asking(page)).toHaveScreenshot(`dialog-${theme}.png`, {
        mask: [asking(page).locator('[data-left]')],
      })
      await axe(page, '[role="dialog"]')
      await asking(page).getByRole('button', { name: 'Shut down', exact: true }).click()
      await expect(card(page, 'shutdown').locator('[data-outcome]')).toHaveText(
        'Done as a dry run: the service logged the commands, and ran none.',
      )
      await page.mouse.move(1279, 799)
      // The focus went back to the button that asked, below: the tab from its top, then its end.
      await view(page).evaluate((scrolled) => scrolled.scrollTo(0, 0))
      await expect(view(page)).toHaveScreenshot(`power-${theme}.png`)
      await view(page).evaluate((scrolled) => scrolled.scrollTo(0, scrolled.scrollHeight))
      await expect(view(page)).toHaveScreenshot(`power-end-${theme}.png`)
      await axe(page)
    })
  })
}
