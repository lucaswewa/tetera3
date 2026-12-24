// The About tab (P1.21), after microscope's test of its About page and Tetera's of its own: the
// computer and the server as the `system` Thing says them, read as one, the uptime counted on;
// each device, its kind, its extension and how it is; the graphics cards and the backend, CUDA on
// the laptop and the CPU on a gate's machine, and why; read again once the connection is back;
// what can't be read, said; what it is for; and its links.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONGEST_CONTACT_RETRY, useConnectionStore } from '../../api'
import { timeUntil } from '../../api/testing'
import { until } from '../../ui/testing'
import About from '../../views/About.vue'
import { EVERY } from '../status'
import { GATE, SystemThings, cameraGone, mountWith, type Mounted } from '../status/testing'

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

function open(service: SystemThings): Mounted {
  const m = mountWith(service, About)
  mounted.push(m)
  return m
}

const fact = (m: Mounted, key: string) =>
  m.find(`[data-fact="${key}"] dd`).textContent?.replace(/\s+/g, ' ').trim()
const facts = (m: Mounted, part: string) =>
  m
    .all(`[data-part="${part}"] .facts > div`)
    .map((row) => [
      row.querySelector('dt')?.textContent?.trim(),
      row.querySelector('dd')?.textContent?.replace(/\s+/g, ' ').trim(),
    ])

describe('the About tab', () => {
  it('says the computer and the server, as the system Thing says them in one read', async () => {
    const service = new SystemThings()
    const m = open(service)
    const heading = m.find('h1')
    expect(heading.textContent).toBe('About')
    expect(m.find('section.about').getAttribute('aria-labelledby')).toBe(heading.id)
    expect(fact(m, 'hostname')).toBe('…')
    await until(() => expect(fact(m, 'hostname')).toBe('LAB-MICROSCOPE-2'))
    const rows = facts(m, 'computer')
    expect(rows.map(([label]) => label)).toEqual([
      'Computer',
      'Windows',
      'Tetera',
      'Extension API',
      'Running',
      'Data folder',
      'Port',
    ])
    expect(Object.fromEntries(rows)).toMatchObject({
      Windows: 'Windows 11 Pro 26H2, build 26300.10251',
      Tetera: 'Version 0.1.0',
      'Extension API': 'Version 1.0.0-alpha.2',
      'Data folder': 'C:\\ProgramData\\Tetera',
      Port: '5000',
    })
    expect(fact(m, 'running')).toMatch(/^Since .+, for 1 h$/)
    expect(service.reads('system/properties')).toBe(1)
    expect(service.reads('system/hostname')).toBe(0)
  })

  it('counts the server’s uptime on between its readings', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(fact(m, 'running')).toMatch(/, for 1 h$/))
    await vi.advanceTimersByTimeAsync(61_000)
    await until(() => expect(fact(m, 'running')).toMatch(/, for 1 h 1 min$/))
    expect(service.reads('system/properties')).toBe(1)
  })

  it('says each device, its kind, the extension it came from, and how it is', async () => {
    const service = new SystemThings()
    service.status = cameraGone()
    const m = open(service)
    await until(() =>
      expect(facts(m, 'hardware')).toEqual([
        ['Stage', 'sim-stage, from The simulated stage 0.1.0: Healthy'],
        ['Objective', 'None configured'],
        ['Illumination', 'None configured'],
        ['Camera', 'sim-camera, from The simulated camera 0.1.0: Degraded'],
      ]),
    )
    const camera = m.find('[data-role="camera"] .level')
    expect(camera.dataset.level).toBe('degraded')
    expect(camera.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true')
    // As the status changes, so does what is said.
    service.status = { ...cameraGone(), level: 'healthy' }
    service.status.devices = service.status.devices.map((one) => ({ ...one, level: 'healthy' }))
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(m.find('[data-role="camera"] .level').dataset.level).toBe('healthy'))
  })

  it('says the graphics cards, and that the server computes with CUDA on the laptop, and why', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(fact(m, 'backend')).toBe('CUDA, on the graphics card'))
    expect(m.find('[data-fact="backend"]').dataset.backend).toBe('cuda')
    expect(fact(m, 'why')).toBe(
      'CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop GPU, device 0: compute capability 8.6, ' +
        '8 GiB, a driver of CUDA 12.7, NVRTC 12.6 compiling for sm_86.',
    )
    const gpus = m
      .all('.gpus li')
      .map((one) => [
        one.querySelector('strong')?.textContent,
        one.querySelector('.gpu-said')?.textContent,
      ])
    expect(gpus).toEqual([
      ['Intel(R) UHD Graphics', 'Intel Corporation, driver 31.0.101.5186, 1 GB of memory'],
      ['NVIDIA GeForce RTX 3070 Ti Laptop GPU', 'NVIDIA, driver 32.0.15.6094, 8 GB of memory'],
    ])
  })

  it('says the server computes on the CPU on a gate’s machine, and why', async () => {
    const service = new SystemThings()
    service.system = { ...GATE }
    const m = open(service)
    await until(() => expect(fact(m, 'backend')).toBe('The processor (CPU)'))
    expect(fact(m, 'why')).toBe(
      'The CPU, as no CUDA driver loads: none of cuda.dll, nvcuda.dll loads.',
    )
    expect(fact(m, 'gpus')).toBe('None found')
    expect(fact(m, 'port')).toBe('Not listening yet')
  })

  it('reads what the server says again once the connection is back', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(fact(m, 'version')).toBe('Version 0.1.0'))
    const connection = useConnectionStore()
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    service.system = { ...service.system, version: '0.1.1', uptime: 2_000 }
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(fact(m, 'version')).toBe('Version 0.1.1'))
    expect(fact(m, 'running')).toMatch(/, for \d+ s$/)
  })

  it('says why what the server runs on couldn’t be read, and reads it on Try again', async () => {
    const service = new SystemThings()
    service.failing.set('system/properties', 'the machine is being probed')
    const m = open(service)
    await until(() =>
      expect(m.find('.notice').textContent).toContain('What the service runs on couldn’t be read'),
    )
    expect(m.find('.notice').textContent).toContain('the machine is being probed')
    service.failing.delete('system/properties')
    const again = m
      .all<HTMLButtonElement>('.notice button')
      .find((one) => one.textContent?.trim() === 'Try again')
    again?.click()
    await until(() => expect(fact(m, 'hostname')).toBe('LAB-MICROSCOPE-2'))
    expect(m.all('.notice')).toHaveLength(0)
  })

  it('shows the newest read, though an older one fails after it', async () => {
    const service = new SystemThings()
    service.failing.set('system/properties', 'the machine is being probed')
    const m = open(service)
    await until(() => expect(m.all('.notice')).toHaveLength(1))
    const again = () =>
      m
        .all<HTMLButtonElement>('.notice button')
        .find((one) => one.textContent?.trim() === 'Try again')
        ?.click()
    // The first asked again is held, and fails once the second has been read.
    const release = service.hold('system/properties')
    again()
    await until(() => expect(service.reads('system/properties')).toBe(2))
    service.failing.delete('system/properties')
    again()
    await until(() => expect(fact(m, 'hostname')).toBe('LAB-MICROSCOPE-2'))
    expect(m.all('.notice')).toHaveLength(0)
    service.failing.set('system/properties', 'too late')
    release()
    await vi.advanceTimersByTimeAsync(0)
    await vi.advanceTimersByTimeAsync(0)
    expect(m.all('.notice')).toHaveLength(0)
    expect(fact(m, 'hostname')).toBe('LAB-MICROSCOPE-2')
  })

  it('says so where the service doesn’t say what it runs on', async () => {
    const service = new SystemThings(['status', 'logs'])
    const m = open(service)
    await until(() =>
      expect(m.find('.notice').textContent).toContain('The service doesn’t say what it runs on'),
    )
    expect(fact(m, 'hostname')).toBe('…')
  })

  it('says, in its own words, what it is for, and where its source and its API are', async () => {
    const service = new SystemThings()
    const m = open(service)
    const use = m.find('[data-part="use"]').textContent ?? ''
    expect(use).toContain('for research and for teaching')
    expect(use).toContain('It is not a medical device')
    const links = m
      .all<HTMLAnchorElement>('[data-part="links"] a')
      .map((link) => [
        link.textContent,
        link.getAttribute('href'),
        link.getAttribute('target'),
        link.getAttribute('rel'),
      ])
    expect(links).toEqual([
      [
        'The source code (opens in a new tab)',
        'https://github.com/lucaswewa/tetera3',
        '_blank',
        'noreferrer',
      ],
      [
        'Report a problem (opens in a new tab)',
        'https://github.com/lucaswewa/tetera3/issues',
        '_blank',
        'noreferrer',
      ],
      ['The service’s API (opens in a new tab)', 'http://tetera.test/docs', '_blank', 'noreferrer'],
    ])
  })
})
