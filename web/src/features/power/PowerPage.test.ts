// The Power tab (P2.18), after Tetera's `web/src/features/power/PowerTab.test.ts` at `407aeb6`,
// over P2.16's `power` Thing faked: each action with what it does and its commands, and why it is
// unavailable here; asked, then confirmed in a dialog that shows the commands, a dry run and the
// seconds left, after which it can't be; the outcome under the action; a dry run asked by the
// page, or made by the service; a refusal for a hardware job, named, with *Force it*, at the
// request or at its confirmation; another without; one request for one press, no button disabled
// so that the focus stays; the actions unread, read again once the connection is back; the
// countdown let go; and a restart followed until a new run answers, or said to be late.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONGEST_CONTACT_RETRY, useConnectionStore } from '../../api'
import { timeUntil } from '../../api/testing'
import { until } from '../../ui/testing'
import Power from '../../views/Power.vue'
import { clockTime } from '../status'
import { EVERY, LATE } from './restart'
import { IN_A_CONSOLE, PowerThings, commandsOf, mountPower, type Mounted } from './testing'

const mounted: Mounted[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.restoreAllMocks()
  document.body.innerHTML = ''
})

/** The tab, over `service`, its actions read. */
async function open(service = new PowerThings()): Promise<Mounted> {
  const m = mountPower(service, Power)
  mounted.push(m)
  await until(() => expect(m.all('[data-action]').length).toBeGreaterThan(0))
  return m
}

const said = (element: Element | null | undefined) =>
  element?.textContent?.replace(/\s+/g, ' ').trim()
const card = (m: Mounted, action: string) => m.find(`[data-action="${action}"]`)
const askButton = (m: Mounted, action: string) =>
  m.find<HTMLButtonElement>(`[data-action="${action}"] [data-ask]`)
const end = (m: Mounted, action: string) => said(card(m, action).querySelector('[data-end]'))
const outcome = (m: Mounted, action: string) =>
  said(card(m, action).querySelector('[data-outcome]'))
const restarting = (m: Mounted) => said(card(m, 'restart_service').querySelector('[data-restart]'))
const refused = (m: Mounted, action: string) =>
  card(m, action).querySelector<HTMLElement>('[data-refused]')
const dialog = () => document.querySelector<HTMLElement>('.ui-dialog') ?? undefined
const confirmButton = () => dialog()!.querySelector<HTMLButtonElement>('[data-confirm]')!
const cancelButton = () =>
  [...dialog()!.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => said(button) === 'Cancel',
  )!
const left = () => said(dialog()?.querySelector('[data-left]'))

/** Presses `button` as a person does: the focus on it, then a click. */
function press(button: HTMLButtonElement): void {
  button.focus()
  button.click()
}

/** Asks for `action`, and waits for the dialog to confirm it. */
async function ask(m: Mounted, action: string): Promise<void> {
  press(askButton(m, action))
  await until(() => expect(dialog()).toBeDefined())
}

/** Confirms the request the dialog shows, and waits for what it came to. */
async function confirm(m: Mounted, action: string): Promise<void> {
  press(confirmButton())
  await until(() =>
    expect(card(m, action).querySelector('[data-outcome], [data-refused]')).not.toBeNull(),
  )
}

describe('the Power tab', () => {
  it('lists each action with what it does and its commands, a dry run to choose', async () => {
    const service = new PowerThings()
    const m = await open(service)
    const heading = m.find('h1')
    expect(said(heading)).toBe('Power')
    expect(m.find('section.power').getAttribute('aria-labelledby')).toBe(heading.id)
    expect(m.all('[data-action]').map((one) => one.dataset.action)).toEqual([
      'restart_service',
      'reboot',
      'shutdown',
    ])
    expect(m.all('[data-action] h2').map(said)).toEqual([
      'Restart the service',
      'Reboot the PC',
      'Shut the PC down',
    ])
    const restart = card(m, 'restart_service')
    expect(restart.getAttribute('aria-labelledby')).toBe(restart.querySelector('h2')?.id)
    expect(said(restart)).toContain(
      "Restarts Tetera's service: unfinished work is cancelled, and it is back in seconds.",
    )
    expect([...restart.querySelectorAll('code')].map(said)).toEqual(commandsOf('restart_service'))
    expect(said(askButton(m, 'restart_service'))).toBe('Restart the service…')
    expect(askButton(m, 'restart_service').classList).toContain('primary')
    expect(askButton(m, 'reboot').classList).toContain('danger')
    expect(askButton(m, 'shutdown').classList).toContain('danger')
    expect(m.all('[data-ask]').every((button) => !button.hasAttribute('disabled'))).toBe(true)
    const choice = m.find('[role="switch"]')
    expect(choice.getAttribute('aria-checked')).toBe('false')
    expect(said(document.querySelector(`label[for="${choice.id}"]`))).toBe('As a dry run')
    expect(said(document.getElementById(choice.getAttribute('aria-describedby') ?? ''))).toBe(
      'The service logs the commands an action would run, and runs none.',
    )
    expect(m.all('[data-dry-server]')).toHaveLength(0)
    expect(m.all('[data-unavailable]')).toHaveLength(0)
    expect(service.reads('power/actions')).toBe(1)
  })

  it('says when the service makes every action a dry run, and offers no choice', async () => {
    const service = new PowerThings()
    service.dryRun = true
    const m = await open(service)
    expect(said(m.find('[data-dry-server]'))).toContain('Every action here is a dry run')
    expect(m.all('[role="switch"]')).toHaveLength(0)
  })

  it('says why restarting is unavailable here, and its button can’t be pressed', async () => {
    const service = new PowerThings()
    service.unavailable = IN_A_CONSOLE
    const m = await open(service)
    const why = card(m, 'restart_service').querySelector<HTMLElement>('[data-unavailable]')
    expect(said(why)).toBe(
      'Unavailable here. The server runs in a console, not as the service `Tetera`, which ' +
        'isn’t installed: restart it where it runs.',
    )
    const button = askButton(m, 'restart_service')
    expect(button.disabled).toBe(true)
    expect(button.getAttribute('aria-describedby')).toBe(why?.id)
    expect(askButton(m, 'reboot').disabled).toBe(false)
    expect(card(m, 'reboot').querySelector('[data-unavailable]')).toBeNull()
  })

  it('says the actions are being read, then lists them', async () => {
    const service = new PowerThings()
    const release = service.hold('actions')
    const m = mountPower(service, Power)
    mounted.push(m)
    await until(() => expect(said(m.find('.reading'))).toBe('Reading the actions…'))
    expect(m.find('.reading').getAttribute('role')).toBe('status')
    release()
    await until(() => expect(m.all('[data-action]')).toHaveLength(3))
    expect(m.all('.reading')).toHaveLength(0)
  })

  it('says why the actions couldn’t be read, and reads them on Try again', async () => {
    const service = new PowerThings()
    service.unread = 'the configuration is being read'
    const m = mountPower(service, Power)
    mounted.push(m)
    await until(() => expect(m.all('[role="alert"]')).toHaveLength(1))
    const notice = m.find('[role="alert"]')
    expect(said(notice)).toContain('The power actions couldn’t be read')
    expect(said(notice)).toContain('The configuration is being read.')
    expect(m.all('[data-action]')).toHaveLength(0)
    service.unread = undefined
    const again = [...notice.querySelectorAll('button')].find((b) => said(b) === 'Try again')
    again?.click()
    await until(() => expect(m.all('[data-action]')).toHaveLength(3))
    expect(m.all('[role="alert"]')).toHaveLength(0)
  })

  it('says when the service offers no power actions', async () => {
    const service = new PowerThings()
    service.servePower = false
    const m = mountPower(service, Power)
    mounted.push(m)
    await until(() => expect(said(m.find('.notice'))).toContain('offers no power actions'))
    expect(m.all('[data-action]')).toHaveLength(0)
    expect(m.all('.reading')).toHaveLength(0)
    expect(service.reads('power/actions')).toBe(0)
  })

  it('reads the actions again once the connection is back', async () => {
    const service = new PowerThings()
    const m = await open(service)
    const connection = useConnectionStore()
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    service.dryRun = true
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(m.all('[data-dry-server]')).toHaveLength(1))
    expect(service.reads('power/actions')).toBe(2)
  })
})

describe('an action', () => {
  it('is asked, confirmed in the dialog, and its outcome said, a dry run the service made', async () => {
    const service = new PowerThings()
    service.dryRun = true
    const m = await open(service)
    await ask(m, 'reboot')
    expect(service.sent).toEqual([['request', { action: 'reboot', dry_run: false, force: false }]])
    const shown = dialog()!
    expect(said(shown.querySelector('h2'))).toBe('Reboot the PC?')
    expect(said(shown.querySelector('.ui-dialog-about'))).toBe('Nothing runs until you confirm.')
    expect(said(shown.querySelector('[data-dry-run]'))).toBe(
      'A dry run: the service logs the commands, and runs none.',
    )
    expect(shown.querySelector('[data-forced]')).toBeNull()
    expect([...shown.querySelectorAll('code')].map(said)).toEqual(commandsOf('reboot'))
    expect(left()).toBe('Confirm within 30 seconds.')
    expect(said(confirmButton())).toBe('Reboot')
    expect(confirmButton().classList).toContain('danger')
    await confirm(m, 'reboot')
    expect(service.sent.at(-1)).toEqual(['confirm', { token: 'token-1' }])
    expect(dialog()).toBeUndefined()
    expect(outcome(m, 'reboot')).toBe(
      'Done as a dry run: the service logged the commands, and ran none.',
    )
    expect(card(m, 'reboot').querySelector('[data-end]')?.getAttribute('role')).toBe('status')
    // The focus is back on the button that asked.
    expect(document.activeElement).toBe(askButton(m, 'reboot'))
  })

  it('that runs says so, with what its commands said', async () => {
    const service = new PowerThings()
    service.output = ['  The PC reboots.  ', '', ' ']
    const m = await open(service)
    await ask(m, 'reboot')
    expect(dialog()?.querySelector('[data-dry-run]')).toBeNull()
    await confirm(m, 'reboot')
    expect(said(card(m, 'reboot').querySelector('[data-outcome]'))).toBe(
      'Confirmed: the PC reboots in a few seconds.',
    )
    expect([...card(m, 'reboot').querySelectorAll('pre')].map(said)).toEqual(['The PC reboots.'])
    expect(restarting(m)).toBeUndefined()
  })

  it('is asked as a dry run when the switch is on', async () => {
    const service = new PowerThings()
    const m = await open(service)
    m.find('[role="switch"]').click()
    await until(() => expect(m.find('[role="switch"]').getAttribute('aria-checked')).toBe('true'))
    await ask(m, 'shutdown')
    expect(service.sent).toEqual([['request', { action: 'shutdown', dry_run: true, force: false }]])
    expect(dialog()?.querySelector('[data-dry-run]')).not.toBeNull()
    await confirm(m, 'shutdown')
    expect(outcome(m, 'shutdown')).toBe(
      'Done as a dry run: the service logged the commands, and ran none.',
    )
  })

  it('is let be when the dialog is cancelled, with nothing sent but the request', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'shutdown')
    press(cancelButton())
    await until(() => expect(dialog()).toBeUndefined())
    await vi.advanceTimersByTimeAsync(1_000)
    expect(service.sent.map(([step]) => step)).toEqual(['request'])
    expect(end(m, 'shutdown')).toBe('')
    expect(document.activeElement).toBe(askButton(m, 'shutdown'))
  })

  it('can’t be confirmed once its time is up, and lets its countdown go', async () => {
    const intervals = vi.spyOn(globalThis, 'setInterval')
    const cleared = vi.spyOn(globalThis, 'clearInterval')
    const m = await open()
    await ask(m, 'reboot')
    const countdown = intervals.mock.results.at(-1)?.value as unknown
    expect(intervals.mock.calls.at(-1)?.[1]).toBe(1_000)
    expect(left()).toBe('Confirm within 30 seconds.')
    await vi.advanceTimersByTimeAsync(1_000)
    expect(left()).toBe('Confirm within 29 seconds.')
    await vi.advanceTimersByTimeAsync(28_000)
    expect(left()).toBe('Confirm within 1 second.')
    expect(confirmButton().disabled).toBe(false)
    const expiry = dialog()!.querySelector('.visually-hidden[role="status"]')
    expect(said(expiry)).toBe('')
    await vi.advanceTimersByTimeAsync(1_000)
    expect(left()).toBe('The time to confirm is up: cancel, and ask again.')
    expect(said(expiry)).toBe('The time to confirm is up.')
    expect(confirmButton().disabled).toBe(true)
    expect(cleared).not.toHaveBeenCalledWith(countdown)
    press(cancelButton())
    await until(() => expect(dialog()).toBeUndefined())
    // Broken on purpose: a countdown kept after its dialog closed failed this.
    expect(cleared).toHaveBeenCalledWith(countdown)
    // Asked again, its time starts again; gone with the tab, the countdown goes too.
    await ask(m, 'reboot')
    expect(left()).toBe('Confirm within 30 seconds.')
    const again = intervals.mock.results.at(-1)?.value as unknown
    mounted.splice(0).forEach((one) => one.unmount())
    expect(cleared).toHaveBeenCalledWith(again)
  })

  it('is confirmed within the time the service gives, counted from before it was asked', async () => {
    const service = new PowerThings()
    service.within = 12
    const m = await open(service)
    const release = service.hold('request')
    press(askButton(m, 'shutdown'))
    await vi.advanceTimersByTimeAsync(5_000)
    release()
    await until(() => expect(dialog()).toBeDefined())
    // Broken on purpose: the time counted from the answer said 12 seconds here.
    expect(left()).toBe('Confirm within 7 seconds.')
    await vi.advanceTimersByTimeAsync(7_000)
    expect(left()).toBe('The time to confirm is up: cancel, and ask again.')
  })

  it('is asked once for one press, and no button is disabled meanwhile', async () => {
    const service = new PowerThings()
    const m = await open(service)
    const release = service.hold('request')
    press(askButton(m, 'reboot'))
    await until(() => expect(end(m, 'reboot')).toBe('Asking…'))
    expect(m.all<HTMLButtonElement>('[data-ask]').some((button) => button.disabled)).toBe(false)
    expect(document.activeElement).toBe(askButton(m, 'reboot'))
    // Pressed again, or another pressed, meanwhile: let be.
    press(askButton(m, 'reboot'))
    press(askButton(m, 'shutdown'))
    press(askButton(m, 'reboot'))
    release()
    await until(() => expect(dialog()).toBeDefined())
    expect(said(dialog()?.querySelector('h2'))).toBe('Reboot the PC?')
    expect(service.sent).toEqual([['request', { action: 'reboot', dry_run: false, force: false }]])
    expect(end(m, 'reboot')).toBe('')
  })

  it('says it is being confirmed, and is confirmed once', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'shutdown')
    const release = service.hold('confirm')
    press(confirmButton())
    await until(() => expect(end(m, 'shutdown')).toBe('Confirming…'))
    expect(askButton(m, 'shutdown').disabled).toBe(false)
    press(askButton(m, 'shutdown'))
    release()
    await until(() => expect(outcome(m, 'shutdown')).toContain('Confirmed'))
    expect(service.sent.map(([step]) => step)).toEqual(['request', 'confirm'])
    expect(outcome(m, 'shutdown')).toBe(
      'Confirmed: the PC shuts down in a few seconds. Someone must switch it on again.',
    )
  })
})

describe('a refusal', () => {
  const CAPTURE = 'Capture (running, job 3)'

  it('for a hardware job names it, and Force it asks past it, the dialog saying so', async () => {
    const service = new PowerThings()
    service.jobs = [CAPTURE]
    const m = await open(service)
    press(askButton(m, 'reboot'))
    await until(() => expect(refused(m, 'reboot')).not.toBeNull())
    expect(dialog()).toBeUndefined()
    const notice = refused(m, 'reboot')!
    expect(notice.getAttribute('role')).toBe('alert')
    expect(said(notice.querySelector('.title'))).toBe(
      'Failed: Refused while a hardware job is under way',
    )
    expect(said(notice.querySelector('.text p'))).toBe(
      `Reboot is refused while a hardware job is queued or running: ${CAPTURE}. Wait for it to ` +
        'end, cancel it, or force the action.',
    )
    press(notice.querySelector<HTMLButtonElement>('[data-force]')!)
    await until(() => expect(dialog()).toBeDefined())
    expect(service.sent.at(-1)).toEqual([
      'request',
      { action: 'reboot', dry_run: false, force: true },
    ])
    expect(refused(m, 'reboot')).toBeNull()
    expect(said(dialog()?.querySelector('[data-forced]'))).toBe(
      'Forced: it runs although a hardware job is queued or running.',
    )
    await confirm(m, 'reboot')
    expect(outcome(m, 'reboot')).toBe('Confirmed: the PC reboots in a few seconds.')
    // Broken on purpose: the focus left on Force it, which went, was lost.
    expect(document.activeElement).toBe(askButton(m, 'reboot'))
  })

  it('of the confirmation, for a job started since, names it, with Force it', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'shutdown')
    service.jobs = [CAPTURE]
    await confirm(m, 'shutdown')
    expect(said(refused(m, 'shutdown'))).toContain(CAPTURE)
    expect(refused(m, 'shutdown')?.querySelector('[data-force]')).not.toBeNull()
    expect(outcome(m, 'shutdown')).toBeUndefined()
  })

  it('of another kind is said in the service’s words, without Force it', async () => {
    const service = new PowerThings()
    service.refusesConfirm = 'not_found: no request waits for the token'
    const m = await open(service)
    await ask(m, 'shutdown')
    await confirm(m, 'shutdown')
    const notice = refused(m, 'shutdown')!
    expect(said(notice.querySelector('.title'))).toBe('Failed: Shut the PC down: not done')
    expect(said(notice.querySelector('.text p'))).toBe('No request waits for the token.')
    expect(notice.querySelector('[data-force]')).toBeNull()
    // Asked again: the refusal gone.
    await ask(m, 'shutdown')
    expect(refused(m, 'shutdown')).toBeNull()
  })
})

describe('a restart', () => {
  const NEXT_RUN = '2026-12-23T11:00:00Z'

  it('confirmed is followed until the service is back, a new run answering', async () => {
    const service = new PowerThings()
    const m = await open(service)
    const connection = useConnectionStore()
    await ask(m, 'restart_service')
    expect(said(dialog()?.querySelector('h2'))).toBe('Restart Tetera’s service?')
    expect(said(confirmButton())).toBe('Restart the service')
    await confirm(m, 'restart_service')
    expect(said(card(m, 'restart_service').querySelector('[data-outcome]'))).toBe(
      'Confirmed: Tetera’s service stops, then starts again.',
    )
    expect([...card(m, 'restart_service').querySelectorAll('pre')].map(said)).toEqual([
      'started as process 4242: the service `Tetera` stops, then starts again',
    ])
    expect(restarting(m)).toBe(
      'Tetera’s service restarts: the app comes back by itself once it answers again.',
    )
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    await until(() =>
      expect(restarting(m)).toBe(
        'Tetera’s service is restarting. The app comes back by itself once it answers.',
      ),
    )
    service.newRun(NEXT_RUN)
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() =>
      expect(restarting(m)).toBe(
        `Tetera’s service is back: it started again at ${clockTime(NEXT_RUN)}.`,
      ),
    )
    // Followed no more, and the actions read again.
    const reads = service.reads('system/started')
    await vi.advanceTimersByTimeAsync(5 * EVERY)
    expect(service.reads('system/started')).toBe(reads)
    expect(service.reads('power/actions')).toBe(2)
  })

  it('is back once a new run answers, though the connection never broke', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'restart_service')
    await confirm(m, 'restart_service')
    await vi.advanceTimersByTimeAsync(3 * EVERY)
    // Broken on purpose: the old run, still answering, taken for the new one, was back here.
    expect(restarting(m)).toMatch(/^Tetera’s service restarts/)
    service.newRun(NEXT_RUN)
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(restarting(m)).toMatch(/^Tetera’s service is back/))
  })

  it('whose answer was lost as the service went is under way', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'restart_service')
    service.confirmGone = true
    await confirm(m, 'restart_service')
    expect(outcome(m, 'restart_service')).toBe(
      'Sent: the service went before it answered, as it restarts.',
    )
    expect(refused(m, 'restart_service')).toBeNull()
    expect(restarting(m)).toMatch(/^Tetera’s service (restarts|is restarting)/)
  })

  it('unanswered as the connection goes is under way at once, whatever comes after', async () => {
    const service = new PowerThings()
    const m = await open(service)
    const connection = useConnectionStore()
    await ask(m, 'restart_service')
    service.confirmRunning = true
    const release = service.hold('confirm')
    press(confirmButton())
    await until(() => expect(end(m, 'restart_service')).toBe('Confirming…'))
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    await until(() =>
      expect(outcome(m, 'restart_service')).toBe(
        'Sent: the service went before it answered, as it restarts.',
      ),
    )
    expect(restarting(m)).toMatch(/^Tetera’s service is restarting/)
    release()
    service.newRun(NEXT_RUN)
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(restarting(m)).toMatch(/^Tetera’s service is back/))
    await vi.advanceTimersByTimeAsync(5_000)
    expect(outcome(m, 'restart_service')).toBe(
      'Sent: the service went before it answered, as it restarts.',
    )
    expect(refused(m, 'restart_service')).toBeNull()
  })

  it('not back within 2 minutes is said to be late, and still followed', async () => {
    const service = new PowerThings()
    const m = await open(service)
    const connection = useConnectionStore()
    await ask(m, 'restart_service')
    await confirm(m, 'restart_service')
    service.server.kill()
    await timeUntil(() => connection.state === 'lost', 20_000)
    await vi.advanceTimersByTimeAsync(LATE)
    await until(() =>
      expect(restarting(m)).toBe(
        'Tetera’s service isn’t back after 2 minutes. The app keeps trying; if it doesn’t come ' +
          'back, start the service in Windows’ Services.',
      ),
    )
    service.newRun(NEXT_RUN)
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(restarting(m)).toMatch(/^Tetera’s service is back/))
  })

  it('that never happened is said to be late while the service still answers', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'restart_service')
    await confirm(m, 'restart_service')
    await vi.advanceTimersByTimeAsync(LATE - EVERY)
    expect(restarting(m)).toMatch(/^Tetera’s service restarts/)
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() =>
      expect(restarting(m)).toBe(
        'Tetera’s service hasn’t restarted within 2 minutes: its restart may have failed. Ask ' +
          'again, or restart it in Windows’ Services.',
      ),
    )
  })

  it('is back once the connection is, when the run’s start couldn’t be read', async () => {
    const service = new PowerThings()
    service.serveSystem = false
    const m = await open(service)
    const connection = useConnectionStore()
    await ask(m, 'restart_service')
    await confirm(m, 'restart_service')
    await vi.advanceTimersByTimeAsync(3 * EVERY)
    expect(restarting(m)).toMatch(/^Tetera’s service restarts/)
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(restarting(m)).toBe('Tetera’s service is back.'))
  })

  it('refused at the confirmation is followed no more', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'restart_service')
    service.jobs = ['Capture (running, job 3)']
    await confirm(m, 'restart_service')
    expect(refused(m, 'restart_service')).not.toBeNull()
    expect(restarting(m)).toBeUndefined()
    const reads = service.reads('system/started')
    await vi.advanceTimersByTimeAsync(5 * EVERY)
    // Broken on purpose: a follow kept after its refusal read the start on here.
    expect(service.reads('system/started')).toBe(reads)
  })

  it('as a dry run is not followed', async () => {
    const service = new PowerThings()
    service.dryRun = true
    const m = await open(service)
    await ask(m, 'restart_service')
    await confirm(m, 'restart_service')
    expect(outcome(m, 'restart_service')).toBe(
      'Done as a dry run: the service logged the commands, and ran none.',
    )
    expect(restarting(m)).toBeUndefined()
    const reads = service.reads('system/started')
    await vi.advanceTimersByTimeAsync(5 * EVERY)
    expect(service.reads('system/started')).toBe(reads)
  })

  it('is followed no more once the tab is gone', async () => {
    const service = new PowerThings()
    const m = await open(service)
    await ask(m, 'restart_service')
    await confirm(m, 'restart_service')
    await vi.advanceTimersByTimeAsync(2 * EVERY)
    expect(service.reads('system/started')).toBeGreaterThan(1)
    mounted.splice(0).forEach((one) => one.unmount())
    const reads = service.reads('system/started')
    await vi.advanceTimersByTimeAsync(5 * EVERY)
    expect(service.reads('system/started')).toBe(reads)
  })
})
