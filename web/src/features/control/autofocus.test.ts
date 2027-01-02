// Autofocus from the Control tab: a run of the `autofocus` workflow as it is set, by its button or
// `a`, its progress said as its job tells it, the button stopping it and keeping the focus, and
// where it focused said; a stop asked for no failure; nothing to focus on said, plainly; refused,
// saying which, while another job holds the instrument, and not while a move holds it for a
// moment; and a microscope that can't autofocus, said. The service's own lines in its log, passed
// by.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { LONGEST_POLL } from '../../api'
import { invocationRecord } from '../../api/testing'
import type { Run } from '../../server-ui/testing'
import { until } from '../../ui/testing'
import Control from '../../views/Control.vue'
import { Decoder, Observers } from '../live-image/testing'
import { heldBy, plainly, progressOf, type AutofocusJob } from './autofocus'
import { ControlService, button, key, mountControl, statusHeldBy, statusMoving } from './testing'
import type { MountedControl } from './testing'
import { readStatus } from '../status'

const mounted: MountedControl[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  new Decoder()
  new Observers()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: ControlService): MountedControl {
  const m = mountControl(service, Control)
  mounted.push(m)
  return m
}

/** The autofocus part of the tab. */
const part = (m: MountedControl) => m.find('.autofocus')

/** Its button, once the service is described: Autofocus, or Stop. */
const ready = (m: MountedControl) =>
  until(() => {
    const found = button('Autofocus', part(m))
    expect(found.disabled).toBe(false)
    return found
  })

/** The `n`th run of autofocus, once it is asked for. */
const run = (service: ControlService, n = 0) =>
  until(() => {
    const found = service.runsOf('autofocus', 'run')[n]
    expect(found).toBeDefined()
    return found!
  })

/** The service's runs followed to their ends: their last poll read. */
const polled = () => vi.advanceTimersByTimeAsync(LONGEST_POLL)

/** Autofocus's job, ended: it found the focus at `z`, from 50 µm below. */
function focusedJob(z: number): AutofocusJob {
  return {
    id: 'job-af',
    spec: { kind: 'autofocus', title: 'Autofocus', owner: 'app', lock: 'exclusive' },
    state: 'succeeded',
    progress: { fraction: 1, message: '' },
    result: {
      datasets: [],
      artifacts: [],
      summary: `In focus at ${z.toFixed(2)} µm, +50.00 µm from where it started`,
      output: { z_um: z, start_um: z - 50, mode: 'fast', rise: 3.1, curve: [] },
    },
    submitted: '2026-12-29T10:00:00Z',
  }
}

/** The notice in the part, once it says something. */
const notice = (m: MountedControl) =>
  until(() => {
    const found = part(m).querySelector<HTMLElement>('.notice')
    expect(found).not.toBeNull()
    return found!
  })

/** A line of the run's log, as the service writes it, and the run read again. */
async function told(taken: Run, line: string): Promise<void> {
  taken.log(line)
  await polled()
}

describe('autofocus', () => {
  it('runs as it is set, saying how far it has got and where it focused, the button keeping the focus', async () => {
    const service = new ControlService()
    const m = open(service)
    const autofocus = await ready(m)
    const progress = part(m).querySelector('.progress')!
    expect(progress.getAttribute('role')).toBe('status')
    expect(progress.textContent?.trim()).toBe('')
    autofocus.focus()
    autofocus.click()
    const taken = await run(service)
    expect(taken.input).toEqual({ settings: {} })
    await until(() => expect(autofocus.textContent?.trim()).toBe('Stop'))
    expect(autofocus.classList.contains('danger')).toBe(true)
    expect(document.activeElement).toBe(autofocus)
    await until(() => expect(progress.textContent?.trim()).toBe('Focusing…'))
    await told(taken, 'job 01940000-0000-7000-8000-000000000001 started')
    expect(progress.textContent?.trim()).toBe('Focusing…')
    await told(taken, '25%, sweeping: from 1150.0 µm to 1270.0 µm')
    await until(() =>
      expect(progress.textContent?.trim()).toBe('25%, sweeping: from 1150.0 µm to 1270.0 µm'),
    )
    expect(part(m).querySelector('.progress')).toBe(progress)
    taken.end('completed', focusedJob(1234.5))
    await polled()
    const said = await notice(m)
    expect(said.textContent).toContain('In focus')
    expect(said.textContent).toContain('In focus at 1234.50 µm, +50.00 µm from where it started.')
    expect(said.getAttribute('role')).toBe('status')
    expect(autofocus.textContent?.trim()).toBe('Autofocus')
    expect(document.activeElement).toBe(autofocus)
    expect(progress.textContent?.trim()).toBe('')
  })

  it('runs by `a` while the tab is shown, and lets `a` be while it runs', async () => {
    const service = new ControlService()
    const m = open(service)
    await ready(m)
    key('keydown', 'a')
    const taken = await run(service)
    expect(taken.input).toEqual({ settings: {} })
    key('keydown', 'a')
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('autofocus', 'run')).toHaveLength(1)
    taken.end('completed', focusedJob(10))
    await polled()
    await notice(m)
    key('keydown', 'A')
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('autofocus', 'run'), 'Shift and a is A').toHaveLength(1)
  })

  it('stops as asked, saying so as no failure', async () => {
    const service = new ControlService()
    const m = open(service)
    const autofocus = await ready(m)
    autofocus.click()
    await run(service)
    const stop = await until(() => button('Stop', part(m)))
    expect(stop).toBe(autofocus)
    stop.click()
    await until(() =>
      expect(service.server.requests('DELETE /api/v1/action_invocations/run-1')).toHaveLength(1),
    )
    await polled()
    const said = await notice(m)
    expect(said.classList.contains('info')).toBe(true)
    expect(said.textContent).toContain('Autofocus stopped')
    expect(said.textContent).toContain('The stage goes back to where it started.')
    expect(button('Autofocus', part(m))).toBe(autofocus)
  })

  it('says plainly that there is nothing to focus on, and what failed', async () => {
    const service = new ControlService()
    const m = open(service)
    ;(await ready(m)).click()
    ;(await run(service)).end(
      'error',
      null,
      'not_found: no focus between 1150.0 µm and 1270.0 µm: the frames’ sharpness hardly changed',
    )
    await polled()
    let said = await notice(m)
    expect(said.textContent).toContain('Nothing to focus on here')
    expect(said.textContent).toContain(
      'no focus between 1150.0 µm and 1270.0 µm: the frames’ sharpness hardly changed. The stage is back where it started.',
    )
    expect(said.textContent).not.toContain('not_found')
    button('Autofocus', part(m)).click()
    await nextTick()
    expect(part(m).querySelector('.notice'), 'a new run clears what was said').toBeNull()
    ;(await run(service, 1)).end('error', null, 'hardware: the camera stopped')
    await polled()
    said = await notice(m)
    expect(said.classList.contains('danger')).toBe(true)
    expect(said.textContent).toContain('Autofocus failed')
    expect(said.textContent).toContain('the camera stopped')
  })

  it('is refused, saying which, while another job holds the instrument', async () => {
    const service = new ControlService()
    service.holds('Z-stack of slide 3')
    const m = open(service)
    ;(await ready(m)).click()
    const said = await notice(m)
    expect(said.textContent).toContain('The microscope is busy')
    expect(said.textContent).toContain(
      'Z-stack of slide 3 holds the instrument: autofocus once it has finished.',
    )
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('autofocus', 'run')).toEqual([])
    service.holds()
    key('keydown', 'a')
    await run(service)
    expect(part(m).querySelector('.notice')).toBeNull()
  })

  it('isn’t refused while a move holds the instrument for a moment: its run waits its turn', async () => {
    // As `a` pressed as a move ends, whose action holds the lock a moment longer (P4.10).
    const service = new ControlService()
    service.moves()
    const m = open(service)
    await ready(m)
    key('keydown', 'a')
    await run(service)
    expect(part(m).querySelector('.notice')).toBeNull()
    expect(button('Stop', part(m)).disabled).toBe(false)
  })

  it('says when the microscope can’t autofocus', async () => {
    const service = new ControlService({ autofocus: false })
    const m = open(service)
    await until(() =>
      expect(part(m).textContent).toContain(
        'This microscope can’t autofocus: it has no camera or no stage.',
      ),
    )
    expect(button('Autofocus', part(m)).disabled).toBe(true)
    key('keydown', 'a')
    await vi.advanceTimersByTimeAsync(0)
    expect(service.server.received.filter((r) => r.method === 'POST')).toEqual([])
  })
})

describe('autofocus’s words', () => {
  it('names what holds the instrument: the job that holds the lock, else a job running', () => {
    expect(heldBy(readStatus(statusHeldBy()))).toBeUndefined()
    expect(heldBy(readStatus(statusHeldBy('Smart stack')))).toBe('Smart stack')
    const status = readStatus(statusHeldBy('Scan'))!
    expect(heldBy({ ...status, lock: { holder: null, waiting: [] } })).toBe('Scan')
    expect(heldBy(undefined)).toBeUndefined()
    // A move holds the lock for a moment, outside any job: nothing the run must wait out.
    expect(heldBy(readStatus(statusMoving()))).toBeUndefined()
  })

  it('takes progress from the run’s latest line of it, passing the service’s own by', () => {
    const record = invocationRecord('run-1', 'running', { thing: 'autofocus', actionName: 'run' })
    const line = (message: string) => ({
      message,
      levelname: 'INFO',
      levelno: 20,
      lineno: 1,
      filename: 'workflow.rs',
      created: '2026-12-29T10:00:00Z',
    })
    expect(progressOf(record)).toBeUndefined()
    const log = [
      line('job 01940000 started'),
      line('10%, sweeping'),
      line('it made dataset 01940000-0000'),
      line('job 01940000 is stopping: asked'),
    ]
    expect(progressOf({ ...record, log })).toBe('10%, sweeping')
  })

  it('says a failure without the kind the service leads it with', () => {
    expect(plainly('not_found: no focus')).toBe('no focus')
    expect(plainly('hardware: the camera stopped')).toBe('the camera stopped')
    expect(plainly('the camera: stopped')).toBe('the camera: stopped')
  })
})
