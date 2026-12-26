// The packages' model (P2.17), ported from Tetera's `extensions.test.ts`: what may be asked of
// each, and the section's rows, by name, with what their manifests say, what this start did,
// what the next will, and whether that waits; and each start in words.
import { describe, expect, it } from 'vitest'
import {
  ACTIONS,
  bySaid,
  changesOf,
  kindOf,
  rowsOf,
  startSaid,
  type Installed,
  type Manifest,
  type Planned,
  type Start,
} from './extensions'
import { manifest } from './testing'

const state = (enabled: boolean, remove = false) => ({
  version: '0.2.0',
  sha256: 'ab',
  enabled,
  remove,
})

const one = (
  id: string,
  about: Manifest | null,
  next: Partial<Installed['next']> = {},
): Installed => ({
  id,
  state: state(true),
  manifest: about,
  next: { version: '0.2.0', does: 'load', guard: null, why: null, ...next },
})

const NUMBERS = manifest('org.example.numbers', 'Numbers')

describe('a package’s changes', () => {
  it('are its removal withdrawn once asked; else enabled or disabled, and removed', () => {
    expect(changesOf(state(true))).toEqual(['disable', 'remove'])
    expect(changesOf(state(false))).toEqual(['enable', 'remove'])
    expect(changesOf(state(true, true))).toEqual(['keep'])
    expect(changesOf(state(false, true))).toEqual(['keep'])
    // One whose state can't be read may only be removed.
    expect(changesOf(null)).toEqual(['remove'])
    expect(changesOf(undefined)).toEqual(['remove'])
  })

  it('each ask for an action: Keep is enable, which withdraws a removal', () => {
    expect(ACTIONS).toEqual({
      enable: 'enable',
      disable: 'disable',
      remove: 'remove',
      keep: 'enable',
    })
  })
})

describe('the section’s rows', () => {
  it('are each package, by its name, then its ID, with what its manifest says', () => {
    const python = manifest('z.beta', 'Beta', {
      provides: {
        devices: ['beta-camera'],
        nodes: [],
        workflows: [],
        panels: ['beta.panel'],
        card_types: [],
      },
      permissions: ['instrument', 'gpu'],
      rust: null,
      python: { entry: 'beta.nodes', requires_python: '>=3.12' },
    })
    const rows = rowsOf(
      [
        one('z.beta', python),
        one('0.zed', manifest('0.zed', 'Zed')),
        one('org.example.numbers', NUMBERS),
        one('b.beta', python),
      ],
      [],
      [],
    )
    expect(rows.map((row) => row.id)).toEqual(['b.beta', 'z.beta', 'org.example.numbers', '0.zed'])
    expect(rows[2]).toMatchObject({
      name: 'Numbers',
      version: '0.2.0',
      publisher: 'Example',
      license: 'MIT OR Apache-2.0',
      kind: 'rust',
      description: 'Nodes on numbers and tables, run across ABI 1.',
      provides: [{ kind: 'nodes', names: ['numbers.add', 'numbers.sum'] }],
      permissions: [],
      changes: ['disable', 'remove'],
    })
    expect(rows[0]).toMatchObject({
      kind: 'python',
      provides: [
        { kind: 'devices', names: ['beta-camera'] },
        { kind: 'panels', names: ['beta.panel'] },
      ],
      permissions: ['instrument', 'gpu'],
    })
    expect(bySaid(rows[2]!)).toBe('Example · MIT OR Apache-2.0 · Rust library')
    expect(bySaid(rows[0]!)).toBe('Example · MIT OR Apache-2.0 · Python module')
  })

  it('name one by its ID when its manifest is unknown, or as it was last known', () => {
    const removed = {
      ...one('org.example.numbers', null, { does: 'removed' }),
      state: state(true, true),
    }
    let [row] = rowsOf([removed], [], [])
    expect(row).toMatchObject({ name: 'org.example.numbers', publisher: undefined, provides: [] })
    expect(bySaid(row!)).toBe('')
    ;[row] = rowsOf([removed], [], [], new Map([['org.example.numbers', NUMBERS]]))
    expect(row).toMatchObject({ name: 'Numbers', publisher: 'Example', changes: ['keep'] })
    // What its manifest says now is taken over what was known.
    ;[row] = rowsOf(
      [one('org.example.numbers', manifest('org.example.numbers', 'Now'))],
      [],
      [],
      new Map([['org.example.numbers', NUMBERS]]),
    )
    expect(row!.name).toBe('Now')
  })

  it('leave out what a manifest says as empty, and know its kind from its code', () => {
    const [row] = rowsOf(
      [one('a', manifest('a', '', { license: '', description: '', rust: null }))],
      [],
      [],
    )
    expect(row).toMatchObject({
      name: 'a',
      license: undefined,
      description: undefined,
      kind: undefined,
    })
    expect(kindOf(null)).toBeUndefined()
    expect(kindOf(NUMBERS)).toBe('rust')
  })

  it('say what this start did, what the next will, and the guard and why when they say', () => {
    const plan: Planned[] = [
      { id: 'a', version: '0.1.0', does: 'load', guard: null, why: null },
      { id: 'b', version: '0.2.0', does: 'refused', guard: 'api', why: 'it needs ABI 2' },
      { id: 'c', version: '0.2.0', does: 'failed', guard: null, why: '' },
    ]
    const rows = rowsOf(
      [
        one('a', manifest('a', 'A')),
        one('b', manifest('b', 'B'), { does: 'refused', guard: 'api', why: 'it needs ABI 2' }),
        one('c', manifest('c', 'C'), { does: 'failed', why: '' }),
        one('d', manifest('d', 'D')),
      ],
      plan,
      [],
    )
    expect(rows.map((row) => [row.now, row.next])).toEqual([
      [
        { version: '0.1.0', does: 'load', guard: undefined, why: undefined },
        { version: '0.2.0', does: 'load', guard: undefined, why: undefined },
      ],
      [
        { version: '0.2.0', does: 'refused', guard: 'api', why: 'it needs ABI 2' },
        { version: '0.2.0', does: 'refused', guard: 'api', why: 'it needs ABI 2' },
      ],
      [
        { version: '0.2.0', does: 'failed', guard: undefined, why: undefined },
        { version: '0.2.0', does: 'failed', guard: undefined, why: undefined },
      ],
      // One installed since this start: none.
      [undefined, { version: '0.2.0', does: 'load', guard: undefined, why: undefined }],
    ])
  })

  it('wait for a restart as the server says, by their ID', () => {
    const rows = rowsOf(
      [one('a', manifest('a', 'A')), one('b', manifest('b', 'B'))],
      [],
      [{ id: 'b', now: null, next: { version: '0.2.0', does: 'load' } }],
    )
    expect(rows.map((row) => row.waits)).toEqual([false, true])
  })

  it('take the version from the next start when the state can’t be read', () => {
    const [row] = rowsOf(
      [{ ...one('a', null, { version: '', does: 'failed' }), state: null }],
      [],
      [],
    )
    expect(row).toMatchObject({ version: '', changes: ['remove'] })
  })
})

describe('a start, in words', () => {
  const [row] = rowsOf([one('a', manifest('a', 'A'))], [], [])
  const start = (does: Planned['does'], parts: Partial<Start> = {}): Start => ({
    version: '0.2.0',
    does,
    guard: undefined,
    why: undefined,
    ...parts,
  })

  it('says what this start did, and what the next will', () => {
    expect(startSaid(start('load'), row!, 'now')).toBe('Loaded')
    expect(startSaid(start('disabled'), row!, 'now')).toBe('Disabled')
    expect(startSaid(start('removed'), row!, 'now')).toBe('Removed')
    expect(startSaid(start('refused'), row!, 'now')).toBe('Refused')
    expect(startSaid(start('failed'), row!, 'now')).toBe('Failed to load')
    expect(startSaid(start('load'), row!, 'next')).toBe('Loads it')
    expect(startSaid(start('disabled'), row!, 'next')).toBe('Leaves it disabled')
    expect(startSaid(start('removed'), row!, 'next')).toBe('Removes it')
    expect(startSaid(start('refused'), row!, 'next')).toBe('Refuses it')
    expect(startSaid(start('failed'), row!, 'next')).toBe('Fails to load it')
  })

  it('says another version, the guard that refused it and why; and none for one since', () => {
    expect(startSaid(start('load', { version: '0.1.0' }), row!, 'now')).toBe(
      'Loaded, version 0.1.0',
    )
    expect(startSaid(start('refused', { guard: 'api', why: 'it needs ABI 2' }), row!, 'now')).toBe(
      'Refused by its api guard: it needs ABI 2',
    )
    expect(startSaid(start('failed', { why: 'its library is missing' }), row!, 'next')).toBe(
      'Fails to load it: its library is missing',
    )
    expect(startSaid(undefined, row!, 'now')).toBe('Not installed yet')
  })
})
