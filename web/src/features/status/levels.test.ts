// The levels as the app shows them (P1.21), after Tetera's tests of its `levels.ts`: a status
// read only in the shape the app shows, the host's checks and the extensions' health with it
// (P2.18), each level's icon and word, why the instrument is at its level, what a change of level
// says, and a moment on the reader's clock.
import { describe, expect, it } from 'vitest'
import { ICONS } from '../../ui/icons'
import { STATUS_ICONS } from './icons'
import { CHECKS, LEVELS, LOOKS, clockTime, readStatus, said, why } from './levels'
import {
  HOST,
  HOST_UNREAD,
  cameraGone,
  diskLow,
  extensionRefused,
  gpuWarm,
  healthy,
  hostRead,
  memoryGone,
  stageInAlarm,
} from './testing'

describe('a status', () => {
  it('is read as it is, in the shape the app shows', () => {
    const status = cameraGone()
    expect(readStatus(status)).toBe(status)
    expect(readStatus(JSON.parse(JSON.stringify(status)))).toEqual(status)
  })

  it('is refused in any other shape', () => {
    const good = healthy()
    const [stage] = good.devices
    const broken: unknown[] = [
      undefined,
      null,
      'healthy',
      [good],
      { ...good, level: 'splendid' },
      { ...good, at: 5 },
      { ...good, devices: 'none' },
      { ...good, devices: [{ ...stage, level: 'fine' }] },
      { ...good, devices: [{ ...stage, reasons: 'loose' }] },
      { ...good, devices: [{ ...stage, reasons: [5] }] },
      { ...good, devices: [{ ...stage, role: undefined }] },
      { ...good, jobs: [{ id: 'job-1' }] },
      { ...good, jobs: undefined },
      { ...good, lock: null },
      { ...good, lock: { waiting: 'everyone' } },
    ]
    for (const value of broken) expect(readStatus(value), JSON.stringify(value)).toBeUndefined()
  })

  it('is read with the host’s checks, or why the host isn’t read, and the extensions’ health', () => {
    for (const status of [hostRead(), diskLow(), memoryGone(), gpuWarm(), extensionRefused()]) {
      expect(readStatus(status)).toBe(status)
    }
    const unread = healthy({ host_unread: HOST_UNREAD, extensions: null })
    expect(readStatus(unread)).toBe(unread)
    expect(readStatus(healthy({ host: [] }))).toEqual(healthy({ host: [] }))
  })

  it('is refused with checks, or extensions, of any other shape', () => {
    const good = hostRead()
    const [disk] = HOST
    const broken: unknown[] = [
      { ...good, host: null },
      { ...good, host: 'read' },
      { ...good, host: [{ ...disk, check: 5 }] },
      { ...good, host: [{ ...disk, level: 'full' }] },
      { ...good, host: [{ ...disk, reasons: 'low' }] },
      { ...good, host: [{ ...disk, reasons: [false] }] },
      { ...good, host: [{ ...disk, reading: undefined }] },
      { ...good, host: [null] },
      { ...good, host_unread: 0 },
      { ...good, extensions: 'loaded' },
      { ...good, extensions: { level: 'healthy', reasons: [] } },
      { ...good, extensions: { level: 'fine', reasons: [], loaded: 1 } },
      { ...good, extensions: { level: 'healthy', reasons: [1], loaded: 1 } },
    ]
    for (const value of broken) expect(readStatus(value), JSON.stringify(value)).toBeUndefined()
  })
})

describe('the levels', () => {
  it('each have an icon, a colour’s token and a word of their own', () => {
    expect(LEVELS).toEqual(['healthy', 'degraded', 'fault'])
    expect(LOOKS.healthy).toEqual({
      drawing: ICONS.success,
      colour: 'var(--success)',
      word: 'Healthy',
    })
    expect(LOOKS.degraded).toEqual({
      drawing: ICONS.warning,
      colour: 'var(--warning)',
      word: 'Degraded',
    })
    expect(LOOKS.fault).toEqual({ drawing: ICONS.failure, colour: 'var(--danger)', word: 'Fault' })
    expect(LOOKS.unknown).toEqual({
      drawing: STATUS_ICONS.unknown,
      colour: 'var(--text-muted)',
      word: 'Unknown',
    })
    const drawings = Object.values(LOOKS).map((look) => look.drawing.paths.join())
    expect(new Set(drawings).size).toBe(4)
    expect(STATUS_ICONS.unknown.paths.length).toBeGreaterThan(0)
  })
})

describe('why', () => {
  it('names each device at the instrument’s level, with its reasons', () => {
    expect(why(cameraGone())).toBe('Camera: disconnected: the cable came out')
    expect(why(stageInAlarm())).toBe('Stage: in alarm: home it to clear it')
    const both = cameraGone()
    const twice = {
      ...both,
      devices: both.devices.map((device) => ({
        ...device,
        level: 'degraded' as const,
        reasons: device.role === 'stage' ? ['slow', 'warm'] : device.reasons,
      })),
    }
    expect(why(twice)).toBe('Stage: slow; warm. Camera: disconnected: the cable came out')
  })

  it('names each of the host’s checks at it, and the extensions, after the devices', () => {
    expect(why(diskLow())).toBe('Disk: C:\\ProgramData\\Tetera: 4.2 GiB free of 451.9 GiB, low')
    expect(why(memoryGone())).toBe('Memory: memory nearly gone: 0.4 GiB of 15.7 GiB free')
    expect(why(gpuWarm())).toBe('GPU: 86 °C, warm; memory nearly full: 7020 of 8192 MiB in use')
    expect(why(extensionRefused())).toMatch(
      /^Extensions: `org\.example\.focus` 1\.2\.0 was refused by its manifest guard: /,
    )
    // A check below the instrument's level isn't why: the camera's fault outweighs the disk.
    const both = { ...diskLow(), level: 'fault' as const, devices: stageInAlarm().devices }
    expect(why(both)).toBe('Stage: in alarm: home it to clear it')
    const all = {
      ...cameraGone(),
      host: diskLow().host,
      extensions: extensionRefused().extensions,
    }
    expect(
      why(all)
        .split('. ')
        .map((part) => part.split(':')[0]),
    ).toEqual(['Camera', 'Disk', 'Extensions'])
    expect(CHECKS).toEqual({ disk: 'Disk', memory: 'Memory', gpu: 'GPU' })
  })

  it('is empty when nothing says why', () => {
    expect(why(healthy())).toBe('')
    expect(why(healthy({ level: 'degraded' }))).toBe('')
  })
})

describe('a change of level', () => {
  it('says nothing for the first level known, nor for the same level again', () => {
    expect(said(undefined, cameraGone())).toBeUndefined()
    expect(said('degraded', cameraGone())).toBeUndefined()
    expect(said('healthy', healthy())).toBeUndefined()
  })

  it('says the new level, and why', () => {
    expect(said('healthy', cameraGone())).toBe(
      'The microscope is degraded. Camera: disconnected: the cable came out.',
    )
    expect(said('degraded', stageInAlarm())).toBe(
      'The microscope has a fault. Stage: in alarm: home it to clear it.',
    )
    expect(said('fault', healthy())).toBe('The microscope is healthy again.')
    expect(said('healthy', diskLow())).toBe(
      'The microscope is degraded. Disk: C:\\ProgramData\\Tetera: 4.2 GiB free of 451.9 GiB, low.',
    )
    expect(said('healthy', memoryGone())).toBe(
      'The microscope has a fault. Memory: memory nearly gone: 0.4 GiB of 15.7 GiB free.',
    )
    expect(said('healthy', healthy({ level: 'degraded' }))).toBe('The microscope is degraded.')
    expect(said('healthy', healthy({ level: 'fault' }))).toBe('The microscope has a fault.')
  })
})

describe('a moment', () => {
  it('is shown on the reader’s clock', () => {
    const shown = clockTime('2026-12-23T09:05:00Z', { timeZone: 'UTC' })
    expect(shown).toBe(
      new Intl.DateTimeFormat(undefined, {
        dateStyle: 'medium',
        timeStyle: 'medium',
        timeZone: 'UTC',
      }).format(new Date(Date.UTC(2026, 11, 23, 9, 5, 0))),
    )
    expect(shown).toContain('2026')
  })

  it('is shown as given when it isn’t one', () => {
    expect(clockTime('soon')).toBe('soon')
  })
})
