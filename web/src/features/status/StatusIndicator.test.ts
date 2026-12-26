// The status indicator (P1.21), after Tetera's tests of its own: the microscope's level as an
// icon over its word, read a second after each read ends and only while it is shown and the
// connection is up; Unknown until it is read, once it goes unconfirmed for 5 s, and as soon as the
// connection is lost; a change from one known level to another said once; and its details in a
// dialog, each device, job and claim on the lock as the service said them, or why there are none;
// and the microscope's computer, its disk, memory and GPU, and the extensions (P2.18).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, nextTick } from 'vue'
import { LONGEST_CONTACT_RETRY, useConnectionStore } from '../../api'
import { timeUntil } from '../../api/testing'
import { until } from '../../ui/testing'
import { EVERY, STALE, useStatusStore } from './status'
import StatusIndicator from './StatusIndicator.vue'
import {
  HOST_UNREAD,
  SystemThings,
  cameraGone,
  diskLow,
  extensionRefused,
  gpuWarm,
  healthy,
  hostRead,
  memoryGone,
  mountWith,
  stageInAlarm,
  type Mounted,
} from './testing'

const mounted: Mounted[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  document.body.innerHTML = ''
})

function open(service: SystemThings, props: Record<string, unknown> = {}): Mounted {
  const m = mountWith(service, Shown, props)
  mounted.push(m)
  return m
}

/** The indicator, shown while its `shown` prop holds, as the shell shows it. */
const Shown = defineComponent({
  props: { shown: { type: Boolean, default: true } },
  setup: (props) => () => (props.shown ? h(StatusIndicator) : null),
})

const button = (m: Mounted) => m.find<HTMLButtonElement>('button.indicator')
const level = (m: Mounted) => button(m).dataset.level
const news = (m: Mounted) => m.find('[data-news]').textContent
const dialog = () => document.querySelector<HTMLElement>('.ui-dialog')
const reads = (service: SystemThings) => service.reads('status/status')

/** The service's work done, on the fake clock, for what should stay as it is. */
async function settled(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0)
  await nextTick()
  await vi.advanceTimersByTimeAsync(0)
}

describe('the status indicator', () => {
  it('shows the microscope’s level as an icon over its word, Unknown until it is read', async () => {
    const service = new SystemThings()
    const m = open(service)
    expect(level(m)).toBe('unknown')
    expect(button(m).textContent).toBe('Status: Unknown')
    expect(button(m).getAttribute('aria-haspopup')).toBe('dialog')
    await until(() => expect(level(m)).toBe('healthy'))
    expect(button(m).textContent).toBe('Status: Healthy')
    const icon = button(m).querySelector<SVGElement>('svg')
    expect(icon?.dataset.level).toBe('healthy')
    expect(icon?.getAttribute('aria-hidden')).toBe('true')
    expect(icon?.style.color).toBe('var(--success)')
  })

  it('says Degraded and Fault, each with its own icon and word', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    const healthyIcon = button(m).querySelector('svg')?.innerHTML
    service.status = cameraGone()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(level(m)).toBe('degraded'))
    expect(button(m).textContent).toBe('Status: Degraded')
    const icon = button(m).querySelector<SVGElement>('svg')
    expect(icon?.style.color).toBe('var(--warning)')
    expect(icon?.innerHTML).not.toBe(healthyIcon)
    service.status = stageInAlarm()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(level(m)).toBe('fault'))
    expect(button(m).textContent).toBe('Status: Fault')
    expect(button(m).querySelector<SVGElement>('svg')?.style.color).toBe('var(--danger)')
  })

  it('reads the status a second after each read ends, never two at once', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    const release = service.hold('status/status')
    await vi.advanceTimersByTimeAsync(EVERY)
    const asked = reads(service)
    // The read held for 3 s: no other begins meanwhile, though the indicator is hidden and shown
    // again, nor until a second after it ends.
    m.props.shown = false
    await settled()
    m.props.shown = true
    await settled()
    await vi.advanceTimersByTimeAsync(3 * EVERY)
    expect(reads(service)).toBe(asked)
    release()
    await vi.advanceTimersByTimeAsync(EVERY / 2)
    expect(reads(service)).toBe(asked)
    await vi.advanceTimersByTimeAsync(EVERY / 2)
    await until(() => expect(reads(service)).toBe(asked + 1))
  })

  it('is Unknown once the status goes unconfirmed for 5 s, and comes back when it is read', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    service.failing.set('status/status', 'the status Thing is restarting')
    await vi.advanceTimersByTimeAsync(STALE - 2 * EVERY)
    expect(level(m)).toBe('healthy')
    await vi.advanceTimersByTimeAsync(2 * EVERY)
    await until(() => expect(level(m)).toBe('unknown'))
    expect(button(m).textContent).toBe('Status: Unknown')
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    const note = dialog()?.querySelector('[data-note]')?.textContent ?? ''
    expect(note).toContain('The status couldn’t be read: ')
    expect(note).toContain('the status Thing is restarting')
    expect(note).toContain('It hasn’t been confirmed for a while: this is how it was last said.')
    // What it last said is still there, as it said it.
    expect(dialog()?.querySelector('.overall')?.getAttribute('data-level')).toBe('healthy')
    service.failing.delete('status/status')
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(level(m)).toBe('healthy'))
    expect(dialog()?.querySelector('[data-note]')).toBeNull()
  })

  it('is Unknown as soon as the connection is lost, though its last read is recent', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    const connection = useConnectionStore()
    const store = useStatusStore()
    // A read that ends late: after the last heartbeat, so the status is still fresh when the
    // connection, lost 5 s after that heartbeat, is.
    const release = service.hold('status/status')
    await vi.advanceTimersByTimeAsync(3 * EVERY)
    release()
    await until(() => expect(store.unread).toBeUndefined())
    service.server.kill()
    await timeUntil(() => connection.state === 'lost', 10_000)
    expect(store.fresh).toBe(true)
    expect(store.level).toBe('unknown')
    await until(() => expect(level(m)).toBe('unknown'))
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    expect(dialog()?.querySelector('[data-note]')?.textContent).toBe(
      'The microscope doesn’t answer: this is its status as it last said it.',
    )
    // Back with the connection.
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(level(m)).toBe('healthy'))
  })

  it('isn’t read while the connection is away, and is read at once when it is back', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    const connection = useConnectionStore()
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    const asked = reads(service)
    await vi.advanceTimersByTimeAsync(STALE)
    expect(reads(service)).toBe(asked)
    service.status = cameraGone()
    service.server.revive()
    await timeUntil(() => connection.state === 'connected', 10_000)
    await until(() => expect(level(m)).toBe('degraded'))
  })

  it('isn’t read where the service has no status, and says so in its details', async () => {
    const service = new SystemThings(['system', 'logs'])
    const m = open(service)
    const connection = useConnectionStore()
    await until(() => expect(connection.state).toBe('connected'))
    await vi.advanceTimersByTimeAsync(3 * EVERY)
    expect(level(m)).toBe('unknown')
    expect(reads(service)).toBe(0)
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    expect(dialog()?.querySelector('[data-note]')?.textContent).toBe(
      'The service doesn’t say how the microscope is.',
    )
  })

  it('stops reading once it isn’t shown', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    m.props.shown = false
    await settled()
    const asked = reads(service)
    await vi.advanceTimersByTimeAsync(5 * EVERY)
    expect(reads(service)).toBe(asked)
    m.props.shown = true
    await until(() => expect(reads(service)).toBe(asked + 1))
  })

  it('says a change from one known level to another once, and not the first', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    expect(news(m)).toBe('')
    const live = m.find('[data-news]')
    expect(live.getAttribute('aria-live')).toBe('polite')
    expect(live.getAttribute('role')).toBeNull()
    service.status = cameraGone()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() =>
      expect(news(m)).toBe('The microscope is degraded. Camera: disconnected: the cable came out.'),
    )
    // Unknown a while, then Degraded again: nothing new to say.
    service.failing.set('status/status', 'busy')
    await vi.advanceTimersByTimeAsync(STALE + EVERY)
    await until(() => expect(level(m)).toBe('unknown'))
    service.failing.delete('status/status')
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(level(m)).toBe('degraded'))
    expect(news(m)).toBe('The microscope is degraded. Camera: disconnected: the cable came out.')
    service.status = healthy()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(news(m)).toBe('The microscope is healthy again.'))
    service.status = stageInAlarm()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() =>
      expect(news(m)).toBe('The microscope has a fault. Stage: in alarm: home it to clear it.'),
    )
    // The computer's checks, and the extensions, say why as the devices do.
    service.status = diskLow()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() =>
      expect(news(m)).toBe(
        'The microscope is degraded. Disk: C:\\ProgramData\\Tetera: 4.2 GiB free of 451.9 GiB, low.',
      ),
    )
    service.status = memoryGone()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() =>
      expect(news(m)).toBe(
        'The microscope has a fault. Memory: memory nearly gone: 0.4 GiB of 15.7 GiB free.',
      ),
    )
  })
})

describe('the status’s details', () => {
  it('open in a dialog from the indicator, and close, the focus back on it', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    button(m).focus()
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    expect(button(m).getAttribute('aria-expanded')).toBe('true')
    expect(dialog()?.querySelector('.ui-dialog-title')?.textContent).toBe('The microscope’s status')
    expect(dialog()?.querySelector('.ui-dialog-about')?.textContent).toBe(
      'How the microscope is, and why, as its service says.',
    )
    const close = [...(dialog()?.querySelectorAll('button') ?? [])].find(
      (b) => b.textContent?.trim() === 'Close',
    )
    close?.click()
    await until(() => expect(dialog()).toBeNull())
    expect(button(m).getAttribute('aria-expanded')).toBe('false')
    await until(() => expect(document.activeElement).toBe(button(m)))
  })

  it('say each device’s level, why and since when', async () => {
    const service = new SystemThings()
    service.status = cameraGone()
    const m = open(service)
    await until(() => expect(level(m)).toBe('degraded'))
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    const overall = dialog()?.querySelector('.overall')
    expect(overall?.getAttribute('data-level')).toBe('degraded')
    expect(overall?.querySelector('strong')?.textContent).toBe('Degraded')
    expect(overall?.textContent).toContain('last changed')
    const devices = [...(dialog()?.querySelectorAll<HTMLElement>('.devices > li') ?? [])]
    expect(devices.map((d) => [d.dataset.role, d.dataset.level])).toEqual([
      ['stage', 'healthy'],
      ['camera', 'degraded'],
    ])
    const camera = devices[1]
    expect(camera?.querySelector('.device strong')?.textContent).toBe('Camera')
    expect(camera?.querySelector('.kind')?.textContent).toBe('sim-camera')
    expect(camera?.querySelector('.level')?.textContent).toBe('Degraded')
    expect([...(camera?.querySelectorAll('.reasons li') ?? [])].map((r) => r.textContent)).toEqual([
      'disconnected: the cable came out',
    ])
    expect(camera?.querySelector('.when')?.textContent).toMatch(/^Since /)
    expect(devices[0]?.querySelector('.reasons')).toBeNull()
    // Each section is named by its heading.
    for (const section of dialog()?.querySelectorAll('section') ?? []) {
      const heading = document.getElementById(section.getAttribute('aria-labelledby') ?? '')
      expect(section.contains(heading)).toBe(true)
    }
  })

  /** The details of `service`'s status, opened from the indicator once it shows `shown`. */
  async function details(service: SystemThings, shown: string): Promise<HTMLElement> {
    const m = open(service)
    await until(() => expect(level(m)).toBe(shown))
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    return dialog()!
  }
  const checks = (within: HTMLElement) =>
    [...within.querySelectorAll<HTMLElement>('[data-host] .checks > li')].map((one) => ({
      check: one.dataset.check,
      level: one.dataset.level,
      name: one.querySelector('strong')?.textContent,
      word: one.querySelector('.level')?.textContent,
      reading: one.querySelector('.reading')?.textContent,
      reasons: [...one.querySelectorAll('.reasons li')].map((r) => r.textContent),
      when: one.querySelector('.when')?.textContent,
    }))

  it('say the computer’s disk, memory and GPU, each with what it read, why and since when', async () => {
    const service = new SystemThings()
    service.status = gpuWarm()
    const shown = await details(service, 'degraded')
    expect(shown.querySelector('[data-host] h3')?.textContent).toBe('The microscope’s computer')
    expect(checks(shown)).toEqual([
      {
        check: 'disk',
        level: 'healthy',
        name: 'Disk',
        word: 'Healthy',
        reading: 'C:\\ProgramData\\Tetera: 151.3 GiB free of 451.9 GiB',
        reasons: [],
        when: expect.stringMatching(/^Since /) as unknown,
      },
      {
        check: 'memory',
        level: 'healthy',
        name: 'Memory',
        word: 'Healthy',
        reading: '9.8 GiB of 15.7 GiB free; 12.4 GiB of the 24.7 GiB commit limit left',
        reasons: [],
        when: expect.stringMatching(/^Since /) as unknown,
      },
      {
        check: 'gpu',
        level: 'degraded',
        name: 'GPU',
        word: 'Degraded',
        reading: 'NVIDIA GeForce RTX 3070 Ti Laptop GPU: 86 °C, 7020 of 8192 MiB in use',
        reasons: ['86 °C, warm', 'memory nearly full: 7020 of 8192 MiB in use'],
        when: expect.stringMatching(/^Since /) as unknown,
      },
    ])
    expect(shown.querySelector('[data-host-unread]')).toBeNull()
    expect(shown.querySelector('[data-host] .checks svg')).not.toBeNull()
    // The devices before the computer, and the jobs after it.
    const headings = [...shown.querySelectorAll('section h3')].map((h) => h.textContent)
    expect(headings).toEqual([
      'Devices',
      'The microscope’s computer',
      'Extensions',
      'Jobs',
      'The instrument’s lock',
    ])
  })

  it('say a fault of the computer’s, as the indicator does', async () => {
    const service = new SystemThings()
    service.status = memoryGone()
    const shown = await details(service, 'fault')
    expect(checks(shown).find((one) => one.check === 'memory')).toMatchObject({
      level: 'fault',
      word: 'Fault',
      reasons: ['memory nearly gone: 0.4 GiB of 15.7 GiB free'],
    })
    expect(shown.querySelector('.overall strong')?.textContent).toBe('Fault')
  })

  it('say why the computer isn’t checked, or that it hasn’t been yet', async () => {
    const service = new SystemThings()
    service.status = healthy({ host_unread: HOST_UNREAD })
    const shown = await details(service, 'healthy')
    expect(shown.querySelector('[data-host-unread]')?.textContent?.trim()).toBe(
      "`TETERA_HOST_HEALTH` is `0`, as on the servers the tests start: the data root's disk, " +
        "the memory and the GPU aren't checked.",
    )
    expect(checks(shown)).toEqual([])
    for (const m of mounted.splice(0)) m.unmount()
    document.body.innerHTML = ''
    const before = new SystemThings()
    const first = await details(before, 'healthy')
    expect(first.querySelector('[data-host-unread]')?.textContent?.trim()).toBe(
      'Its disk, memory and GPU haven’t been checked yet.',
    )
  })

  it('say the extensions loaded, and each refused or failed, by name and why', async () => {
    const service = new SystemThings()
    service.status = extensionRefused()
    const shown = await details(service, 'degraded')
    const extensions = shown.querySelector<HTMLElement>('[data-extensions]')
    expect(extensions?.dataset.level).toBe('degraded')
    expect(extensions?.querySelector('strong')?.textContent).toBe('5 packages loaded')
    expect(extensions?.querySelector('.level')?.textContent).toBe('Degraded')
    expect(
      [...(extensions?.querySelectorAll('.reasons li') ?? [])].map((r) => r.textContent),
    ).toEqual(extensionRefused().extensions?.reasons)
    for (const m of mounted.splice(0)) m.unmount()
    document.body.innerHTML = ''
    const one = new SystemThings()
    one.status = hostRead({ extensions: { level: 'healthy', reasons: [], loaded: 1 } })
    const loaded = await details(one, 'healthy')
    expect(loaded.querySelector('[data-extensions] strong')?.textContent).toBe('1 package loaded')
    expect(loaded.querySelector('[data-extensions] .reasons')).toBeNull()
    for (const m of mounted.splice(0)) m.unmount()
    document.body.innerHTML = ''
    // A host without P2.09's packages says nothing of them.
    const none = await details(new SystemThings(), 'healthy')
    expect(none.querySelector('[data-extensions]')).toBeNull()
  })

  it('say the jobs running and waiting, and who holds the lock and who waits for it', async () => {
    const service = new SystemThings()
    const capture = { type: 'job', id: 'job-1' } as const
    const scan = { type: 'job', id: 'job-2' } as const
    service.status = healthy({
      jobs: [
        {
          id: 'job-1',
          kind: 'tetera.capture',
          title: 'Capture a stack',
          owner: 'Ada',
          state: 'running',
          submitted: '2026-12-23T09:01:00Z',
          started: '2026-12-23T09:02:00Z',
        },
        {
          id: 'job-2',
          kind: 'tetera.scan',
          title: 'Scan the slide',
          owner: '',
          state: 'queued',
          submitted: '2026-12-23T09:03:00Z',
        },
      ],
      lock: {
        holder: {
          claim: { work: capture, kind: 'tetera.capture', title: 'Capture a stack', owner: 'Ada' },
          since: { mono: 120_000, utc: '2026-12-23T09:02:00Z' },
          depth: 1,
        },
        waiting: [{ work: scan, kind: 'tetera.scan', title: 'Scan the slide', owner: '' }],
      },
    })
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    const jobs = [...(dialog()?.querySelectorAll<HTMLElement>('.jobs > li') ?? [])]
    expect(jobs.map((j) => [j.dataset.state, j.querySelector('strong')?.textContent])).toEqual([
      ['running', 'Capture a stack'],
      ['queued', 'Scan the slide'],
    ])
    expect(jobs[0]?.querySelector('.when')?.textContent).toMatch(/^Running since .+, for Ada$/)
    const waiting = jobs[1]?.querySelector('.when')?.textContent
    expect(waiting).toMatch(/^Waiting since /)
    expect(waiting).not.toContain(', for')
    const held = dialog()?.querySelector('[data-lock="held"]')
    expect(held?.querySelector('strong')?.textContent).toBe('Capture a stack')
    expect(held?.textContent?.trim()).toMatch(/^Held by Capture a stack, for Ada, since /)
    expect(
      [...(dialog()?.querySelectorAll('.waiting li') ?? [])].map((w) => w.textContent?.trim()),
    ).toEqual(['Scan the slide'])
  })

  it('say when nothing runs, nothing holds the lock, and no device is named', async () => {
    const service = new SystemThings()
    service.status = healthy({ devices: [] })
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    const text = dialog()?.textContent ?? ''
    expect(text).toContain('The configuration names no device.')
    expect(text).toContain('No job is running or waiting.')
    expect(dialog()?.querySelector('[data-lock="free"]')?.textContent?.trim()).toBe(
      'Free: nothing holds the instrument.',
    )
    expect(dialog()?.querySelector('.waiting')).toBeNull()
  })

  it('say why there is no status, before one is read', async () => {
    const service = new SystemThings()
    const release = service.hold('status/status')
    const m = open(service)
    button(m).click()
    await until(() => expect(dialog()).not.toBeNull())
    await until(() => expect(reads(service)).toBe(1))
    expect(dialog()?.querySelector('[data-note]')?.textContent).toBe(
      'The status hasn’t been read yet.',
    )
    service.failing.set('status/status', 'the status Thing is restarting')
    release()
    await until(() =>
      expect(dialog()?.querySelector('[data-note]')?.textContent).toContain(
        'the status Thing is restarting',
      ),
    )
    expect(dialog()?.querySelector('.overall')).toBeNull()
  })

  it('keep a status that isn’t one out, and say so', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(level(m)).toBe('healthy'))
    service.server.routes.set('GET /api/v1/status/status', { level: 'splendid' })
    await vi.advanceTimersByTimeAsync(STALE + EVERY)
    await until(() => expect(level(m)).toBe('unknown'))
    expect(useStatusStore().unread).toBe('the service said something that isn’t a status')
  })
})
