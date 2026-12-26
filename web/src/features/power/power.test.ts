// Power's two steps and the Power tab's model (P2.18), after Tetera's `web/src/api/power.test.ts`
// and `web/src/features/power/power.test.ts` at `407aeb6`: an action asked for, never as a dry
// run of the page's own making, and the request confirmed by its token, once; each refusal in
// the service's words, one for a hardware job told from another; the seconds left to confirm;
// the actions read as the service lists them, and nothing else; a restart's confirmation lost as
// the service goes, told from a refusal; and the words for each outcome.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError } from '../../api'
import {
  LOCK_SAID,
  askPower,
  confirmPower,
  done,
  readActions,
  refusal,
  refusedForJob,
  said,
  secondsLeft,
  sentenceOf,
  wentAway,
  wordsOf,
  type PowerOutcome,
} from './power'
import { IN_A_CONSOLE, LISTED, PowerThings, commandsOf, powerOf } from './testing'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  vi.useRealTimers()
})

/** What `promise` rejected with; it fails the test if it resolved. */
async function failure(promise: Promise<unknown>): Promise<ApiError> {
  try {
    await promise
  } catch (error) {
    if (error instanceof ApiError) return error
    throw error
  }
  throw new Error('it resolved')
}

describe('power’s two steps', () => {
  it('ask for an action, then confirm the request by its token, once', async () => {
    const service = new PowerThings()
    const power = powerOf(service)
    const request = await askPower(power, 'reboot')
    expect(request).toMatchObject({
      token: 'token-1',
      action: 'reboot',
      dry_run: false,
      commands: commandsOf('reboot'),
    })
    expect(await confirmPower(power, request)).toEqual({
      action: 'reboot',
      dry_run: false,
      commands: commandsOf('reboot'),
      output: service.output,
    })
    expect(service.sent).toEqual([
      ['request', { action: 'reboot', dry_run: false, force: false }],
      ['confirm', { token: 'token-1' }],
    ])
    const again = await failure(confirmPower(power, request))
    expect(again.message).toMatch(/^not_found: no request waits for the token "token-1"/)
    expect(again.reason).toBe('not_found')
  })

  it('ask a dry run, or force, only when told; the service may make every request a dry run', async () => {
    const service = new PowerThings()
    const power = powerOf(service)
    expect(await askPower(power, 'shutdown', { dryRun: true })).toMatchObject({ dry_run: true })
    await askPower(power, 'shutdown', { force: true })
    service.dryRun = true
    const made = await askPower(power, 'shutdown')
    expect(made.dry_run).toBe(true)
    expect(await confirmPower(power, made)).toMatchObject({ dry_run: true, output: [] })
    expect(service.inputs('request')).toEqual([
      { action: 'shutdown', dry_run: true, force: false },
      { action: 'shutdown', dry_run: false, force: true },
      { action: 'shutdown', dry_run: false, force: false },
    ])
  })

  it('are refused while a hardware job is queued or running, naming it, unless forced', async () => {
    const service = new PowerThings()
    const power = powerOf(service)
    service.jobs = ['Capture (running, job 3)']
    const refused = await failure(askPower(power, 'reboot'))
    expect(refused.kind).toBe('busy')
    expect(refusedForJob(refused)).toBe(true)
    expect(refusal(refused)).toEqual({
      refused:
        'reboot is refused while a hardware job is queued or running: Capture (running, job 3). ' +
        'Wait for it to end, cancel it, or force the action',
      forJob: true,
    })
    const forced = await askPower(power, 'reboot', { force: true })
    expect(await confirmPower(power, forced)).toMatchObject({ action: 'reboot' })
  })

  it('are refused at the confirmation too, for a job that came after the request', async () => {
    const service = new PowerThings()
    const power = powerOf(service)
    const request = await askPower(power, 'shutdown')
    service.jobs = ['Scan (queued, job 4)', 'Capture (running, job 3)']
    const refused = await failure(confirmPower(power, request))
    expect(refusal(refused)).toEqual({
      refused:
        'shutdown is refused while hardware jobs are queued or running: Scan (queued, job 4), ' +
        'Capture (running, job 3). Wait for them to end, cancel them, or force the action',
      forJob: true,
    })
  })

  it('refuse a restart where the server isn’t the service, saying why, which isn’t for a job', async () => {
    const service = new PowerThings()
    service.unavailable = IN_A_CONSOLE
    const refused = await failure(askPower(powerOf(service), 'restart_service'))
    expect(refused.reason).toBe('invalid_argument')
    expect(refusal(refused)).toEqual({
      refused: `restart_service is unavailable: ${IN_A_CONSOLE}`,
      forJob: false,
    })
  })
})

describe('a refusal', () => {
  it('for a hardware job is told by its kind, busy, and said without it', () => {
    const busy = new ApiError('busy', 'busy: reboot is refused', { reason: 'busy' })
    expect(refusal(busy)).toEqual({ refused: 'reboot is refused', forJob: true })
    const other = new ApiError('failed', 'not_found: no request', { reason: 'not_found' })
    expect(refusal(other)).toEqual({ refused: 'no request', forJob: false })
    // Broken on purpose: a refusal told by its words, not its kind, made this one for a job.
    expect(refusal(new Error('busy: like one'))).toEqual({ refused: 'like one', forJob: false })
    expect(refusal('gone')).toEqual({ refused: 'gone', forJob: false })
  })

  it('is said as a sentence, in the service’s words', () => {
    expect(wordsOf('busy: reboot is refused')).toBe('reboot is refused')
    // Not teta-wot's of its lock after them, which no power action takes.
    expect(wordsOf(`busy: reboot is refused, or force it${LOCK_SAID}`)).toBe(
      'reboot is refused, or force it',
    )
    expect(wordsOf(`not_found: no request${LOCK_SAID} here`)).toBe(`no request${LOCK_SAID} here`)
    expect(wordsOf('invalid_argument: it isn’t')).toBe('it isn’t')
    expect(wordsOf('the service couldn’t be reached')).toBe('the service couldn’t be reached')
    expect(sentenceOf('reboot is refused')).toBe('Reboot is refused.')
    expect(sentenceOf(' Done. ')).toBe('Done.')
    expect(sentenceOf('')).toBe('')
  })
})

describe('a restart’s confirmation', () => {
  it('lost as the service goes is told from a refusal', () => {
    expect(wentAway(new ApiError('network', 'the service couldn’t be reached'))).toBe(true)
    expect(wentAway(new ApiError('timeout', 'the service gave no answer in time'))).toBe(true)
    expect(wentAway(new ApiError('server', 'Bad Gateway', { status: 502 }))).toBe(true)
    // Its invocation, gone with the run that kept it.
    expect(wentAway(new ApiError('refused', 'Not Found', { status: 404 }))).toBe(true)
    expect(wentAway(new ApiError('refused', 'Bad Request', { status: 400 }))).toBe(false)
    expect(wentAway(new ApiError('failed', 'not_found: no request', { reason: 'not_found' }))).toBe(
      false,
    )
    expect(wentAway(new ApiError('busy', 'busy: refused', { reason: 'busy' }))).toBe(false)
    expect(wentAway(new ApiError('aborted', 'the call was given up'))).toBe(false)
    expect(wentAway(new TypeError('Failed to fetch'))).toBe(false)
  })

  it('lost before the service answered rejects as no answer, which went away', async () => {
    const service = new PowerThings()
    const power = powerOf(service)
    const request = await askPower(power, 'restart_service')
    service.confirmGone = true
    const lost = await failure(confirmPower(power, request))
    expect(lost.kind).toBe('network')
    expect(wentAway(lost)).toBe(true)
  })
})

describe('the seconds left', () => {
  it('count down in whole seconds from the request, none once the time is up', () => {
    expect(secondsLeft(1_000, 30, 1_000)).toBe(30)
    expect(secondsLeft(1_000, 30, 1_999)).toBe(30)
    expect(secondsLeft(1_000, 30, 2_000)).toBe(29)
    expect(secondsLeft(1_000, 30, 30_001)).toBe(1)
    expect(secondsLeft(1_000, 30, 31_000)).toBe(0)
    expect(secondsLeft(1_000, 30, 99_000)).toBe(0)
    expect(secondsLeft(0, 2.5, 0)).toBe(3)
  })
})

describe('the actions', () => {
  const listed = {
    dry_run: false,
    confirm_within_s: 30,
    actions: LISTED.map((one) => ({ ...one, unavailable: null })),
  }

  it('are read as the service lists them', () => {
    expect(readActions(listed)).toEqual(listed)
    const unavailable = { ...listed, actions: [{ ...LISTED[0], unavailable: IN_A_CONSOLE }] }
    expect(readActions(unavailable)).toEqual(unavailable)
    const without = {
      ...listed,
      actions: LISTED.map(({ action, what, commands }) => ({ action, what, commands })),
    }
    expect(readActions(without)).toEqual(without)
  })

  it('are nothing of another shape', () => {
    const wrong: unknown[] = [
      undefined,
      null,
      [],
      'actions',
      { ...listed, dry_run: 'no' },
      { ...listed, confirm_within_s: 0 },
      { ...listed, confirm_within_s: Number.NaN },
      { ...listed, confirm_within_s: '30' },
      { ...listed, actions: {} },
      { ...listed, actions: [{ ...LISTED[0], action: 'restart_wsl' }] },
      { ...listed, actions: [{ ...LISTED[0], what: 1 }] },
      { ...listed, actions: [{ ...LISTED[0], commands: 'shutdown.exe' }] },
      { ...listed, actions: [{ ...LISTED[0], commands: [1] }] },
      { ...listed, actions: [{ ...LISTED[0], unavailable: 1 }] },
      { ...listed, actions: [null] },
    ]
    for (const value of wrong) expect(readActions(value), JSON.stringify(value)).toBeUndefined()
  })
})

describe('an outcome', () => {
  const outcome = (parts: Partial<PowerOutcome> = {}): PowerOutcome => ({
    action: 'reboot',
    dry_run: false,
    commands: [],
    output: [],
    ...parts,
  })

  it('shows the commands’ output that says something, trimmed', () => {
    expect(said(outcome({ output: [' a \n', '', '  ', 'b'] }))).toEqual(['a', 'b'])
  })

  it('is said for each action, and as a dry run for any', () => {
    expect(done('restart_service', outcome())).toBe(
      'Confirmed: Tetera’s service stops, then starts again.',
    )
    expect(done('reboot', outcome())).toBe('Confirmed: the PC reboots in a few seconds.')
    expect(done('shutdown', outcome())).toBe(
      'Confirmed: the PC shuts down in a few seconds. Someone must switch it on again.',
    )
    for (const action of ['restart_service', 'reboot', 'shutdown'] as const) {
      expect(done(action, outcome({ dry_run: true }))).toBe(
        'Done as a dry run: the service logged the commands, and ran none.',
      )
    }
  })
})
