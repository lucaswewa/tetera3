// What the About tab makes of what the server says (P1.21): the `system` Thing's properties read
// as one, and refused in another shape; Windows, the backend, its reason and the uptime in words;
// and which extension provided each kind of device.
import { describe, expect, it } from 'vitest'
import { EXTENSIONS, GATE, LAPTOP, REGISTERED } from '../status/testing'
import {
  ISSUES,
  REPOSITORY,
  backendSaid,
  durationSaid,
  providers,
  readFacts,
  sentence,
  windowsSaid,
} from './about'

describe('the system’s facts', () => {
  it('are read as they are, on the laptop and on a gate’s machine', () => {
    expect(readFacts(LAPTOP)).toBe(LAPTOP)
    expect(readFacts(GATE)).toBe(GATE)
    expect(readFacts(JSON.parse(JSON.stringify(LAPTOP)))).toEqual(LAPTOP)
    expect(readFacts({ ...LAPTOP, windows: null })).toBeDefined()
  })

  it('are refused in any other shape', () => {
    const broken: unknown[] = [
      undefined,
      null,
      [LAPTOP],
      'LAB-MICROSCOPE-2',
      { ...LAPTOP, hostname: 7 },
      { ...LAPTOP, started: undefined },
      { ...LAPTOP, uptime: '1 h' },
      { ...LAPTOP, port: '5000' },
      { ...LAPTOP, windows: 'Windows 11' },
      { ...LAPTOP, gpus: 'none' },
      { ...LAPTOP, gpus: [{ vendor: 'NVIDIA' }] },
      { ...LAPTOP, backend: 'cuda' },
      { ...LAPTOP, backend: { name: 'cuda' } },
    ]
    for (const value of broken) expect(readFacts(value), JSON.stringify(value)).toBeUndefined()
  })
})

describe('in words', () => {
  it('Windows is its edition, release and build', () => {
    expect(windowsSaid(LAPTOP.windows)).toBe('Windows 11 Pro 26H2, build 26300.10251')
    expect(windowsSaid({ name: 'Windows 11 Pro', build: '26100.1' })).toBe(
      'Windows 11 Pro, build 26100.1',
    )
    expect(windowsSaid({ name: 'Windows 11 Pro', release: null, build: '26100.1' })).toBe(
      'Windows 11 Pro, build 26100.1',
    )
    expect(windowsSaid(null)).toBe('Not known')
  })

  it('the backend is named for people, and its reason is a sentence', () => {
    expect(backendSaid('cuda')).toBe('CUDA, on the graphics card')
    expect(backendSaid('cpu')).toBe('The processor (CPU)')
    expect(backendSaid('vulkan')).toBe('vulkan')
    expect(sentence('the CPU, as TETERA_FORCE_CPU asks')).toBe('The CPU, as TETERA_FORCE_CPU asks.')
    expect(sentence('Done already.')).toBe('Done already.')
    expect(sentence('  ')).toBe('')
  })

  it('a span of time is its two largest units', () => {
    expect(durationSaid(0)).toBe('0 s')
    expect(durationSaid(999)).toBe('0 s')
    expect(durationSaid(45_000)).toBe('45 s')
    expect(durationSaid(65_000)).toBe('1 min 5 s')
    expect(durationSaid(3_600_000)).toBe('1 h')
    expect(durationSaid(3_660_000)).toBe('1 h 1 min')
    expect(durationSaid(90_061_000)).toBe('1 d 1 h')
    expect(durationSaid(-5)).toBe('0 s')
  })
})

describe('the extensions', () => {
  it('name who provided each kind of device, by name and version', () => {
    const by = providers(REGISTERED, EXTENSIONS)
    expect([...by]).toEqual([
      ['sim-camera', 'The simulated camera 0.1.0'],
      ['sim-stage', 'The simulated stage 0.1.0'],
    ])
    // One not listed is named by its ID.
    expect(providers([{ what: 'device', id: 'x', by: 'acme.x' }], []).get('x')).toBe('acme.x')
  })

  it('and the source and its issues are where the repository is', () => {
    expect(REPOSITORY).toBe('https://github.com/lucaswewa/tetera3')
    expect(ISSUES).toBe('https://github.com/lucaswewa/tetera3/issues')
  })
})
