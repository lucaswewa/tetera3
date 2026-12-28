// Settings › Extensions (P2.17), ported in part from Tetera's `ExtensionsSection.test.ts`, over
// the fake service's Things: listed in the tab's pane while the service serves `extensions`;
// each package by what its manifest says and what the starts do; disabled, enabled, removed and
// kept, each read again at once, one at a time, a refusal by its package; read every 5 s; a
// package chosen and installed, refused by its guard, too large, or given up; what waits for the
// next start, and power's restart, unavailable, asked for, refused, a dry run or under way; and
// the live view's node, chosen with its form or as JSON, refused by its parameters, cleared, and
// taken out.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONGEST_CONTACT_RETRY, useConnectionStore } from '../../api'
import { json, never, timeUntil } from '../../api/testing'
import { press, until } from '../../ui/testing'
import { Decoder, Observers } from '../live-image/testing'
import { button, control } from '../settings/testing'
import type { PowerActions } from './restart'
import {
  ExtensionsService,
  choose,
  fact,
  listed,
  loaded,
  manifest,
  mountSection,
  powerActions,
  row,
  since,
  tetx,
  type ExtensionsParts,
  type MountedSection,
} from './testing'

const mounted: MountedSection[] = []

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

const NUMBERS = 'org.example.numbers'
const BETA = 'org.example.beta'

/** The fake service as `parts` asks, with `packages` installed. */
function serving(
  packages = [loaded(NUMBERS, 'Numbers')],
  parts: ExtensionsParts = {},
): ExtensionsService {
  const service = new ExtensionsService(parts)
  service.packages = packages
  service.sync()
  return service
}

async function open(service = serving(), path?: string): Promise<MountedSection> {
  const m = await mountSection(service, path)
  mounted.push(m)
  return m
}

/** What `element` says, its spaces as one. */
const words = (element: Element | null | undefined) =>
  element?.textContent?.replace(/\s+/g, ' ').trim()

/** A notice's title, its tone said first, and what it says. */
const notice = (element: Element | null | undefined) => ({
  title: words(element?.querySelector('.title')),
  text: words(element?.querySelector('.text')),
})

/** The buttons of row `id`'s changes: each one's label and kind. */
const changes = (m: MountedSection, id: string) =>
  [...row(m, id).querySelectorAll<HTMLButtonElement>('button[data-change]')].map((b) => [
    b.textContent?.trim(),
    b.dataset.change,
    b.className.includes('danger') ? 'danger' : 'outlined',
  ])

/** Chooses `label` in the select labelled `name`. */
async function chooseIn(m: MountedSection, name: string, label: string): Promise<void> {
  const trigger = control<HTMLElement>(document.body, name)
  press(trigger, 'Enter')
  const option = await until(() => {
    const found = m.all('[role="option"]').find((one) => one.textContent?.trim() === label)
    expect(found, label).toBeDefined()
    return found
  })
  option?.click()
  await until(() => expect(trigger.textContent?.trim()).toBe(label))
}

describe('the section', () => {
  it('is listed among the microscope’s settings while the service serves the packages', async () => {
    const m = await open(serving(), '/settings')
    const links = () => m.all('.pane a').map((a) => a.textContent?.trim())
    await until(() => expect(links()).toContain('Extensions'))
    expect(links()).toEqual([
      'Display',
      'Stage control',
      'Stage',
      'Camera',
      'Camera–stage mapping',
      'Calibration',
      'Extensions',
      'System',
    ])
    await m.router.push('/settings/extensions')
    await until(() => expect(m.find('#settings-section-title').textContent).toBe('Extensions'))
    expect(m.find('.kept').textContent).toBe('Kept by the microscope, for everyone who uses it.')
  })

  it('isn’t listed where the service serves none, and says so if it is followed', async () => {
    const m = await open(serving([], { extensions: false }))
    await until(() =>
      expect(words(m.find('.extensions'))).toBe('This microscope takes no extensions.'),
    )
    expect(m.all('.pane a').map((a) => a.textContent?.trim())).not.toContain('Extensions')
  })
})

describe('the packages listed', () => {
  it('are each by its name: who made it, what it provides and asks for, and what this start did', async () => {
    const beta = loaded(BETA, 'Beta', '0.3.0')
    beta.manifest = manifest(BETA, 'Beta', {
      version: '0.3.0',
      provides: {
        devices: ['beta-camera'],
        nodes: [],
        workflows: ['beta.scan'],
        panels: [],
        card_types: [],
      },
      permissions: ['instrument'],
      rust: null,
      python: { entry: 'beta.nodes', requires_python: '>=3.12' },
    })
    const m = await open(serving([beta, loaded(NUMBERS, 'Numbers')]))
    await until(() => expect(listed(m)).toEqual([BETA, NUMBERS]))
    const numbers = row(m, NUMBERS)
    expect(numbers.querySelector('h4')?.textContent).toBe('Numbers')
    expect(numbers.querySelector('.version')?.textContent).toBe('0.1.0')
    expect(numbers.querySelector('.by')?.textContent).toBe(
      'Example · MIT OR Apache-2.0 · Rust library',
    )
    expect(numbers.querySelector('.description')?.textContent).toBe(
      'Nodes on numbers and tables, run across ABI 1.',
    )
    expect(fact(m, NUMBERS, 'data-fact="id"')).toBe(NUMBERS)
    expect(fact(m, NUMBERS, 'data-provides="nodes"')).toBe('numbers.add, numbers.sum')
    expect(numbers.querySelector('[data-provides="devices"]')).toBeNull()
    expect(numbers.querySelector('[data-fact="permissions"]')).toBeNull()
    expect(fact(m, NUMBERS, 'data-start="now"')).toBe('Loaded')
    // Nothing waits: no next start, and no mark.
    expect(numbers.querySelector('[data-start="next"]')).toBeNull()
    expect(numbers.querySelector('.waits')).toBeNull()
    expect(numbers.dataset.waits).toBeUndefined()
    expect(changes(m, NUMBERS)).toEqual([
      ['Disable', 'disable', 'outlined'],
      ['Remove', 'remove', 'danger'],
    ])
    expect(button('Disable Numbers', numbers)).toBeDefined()
    expect(row(m, BETA).querySelector('.by')?.textContent).toBe(
      'Example · MIT OR Apache-2.0 · Python module',
    )
    expect(fact(m, BETA, 'data-provides="devices"')).toBe('beta-camera')
    expect(fact(m, BETA, 'data-provides="workflows"')).toBe('beta.scan')
    expect(fact(m, BETA, 'data-fact="permissions"')).toBe('The instrument')
  })

  it('say what waits: one installed since this start, one refused and why, another version', async () => {
    const fresh = since('a.since', 'Since')
    const refused = loaded('b.refused', 'Refused', '0.1.0', {
      version: '0.1.0',
      does: 'refused',
      why: 'its library is of ABI 2, not 1',
    })
    const newer = loaded('c.newer', 'Newer', '0.2.0', { version: '0.1.0', does: 'load' })
    const m = await open(serving([fresh, refused, newer]))
    await until(() => expect(listed(m)).toEqual(['c.newer', 'b.refused', 'a.since']))
    expect(fact(m, 'a.since', 'data-start="now"')).toBe('Not installed yet')
    expect(fact(m, 'a.since', 'data-start="next"')).toBe('Loads it')
    expect(row(m, 'a.since').querySelector('.waits')?.textContent).toBe('Waits for a restart')
    expect(row(m, 'a.since').dataset.waits).toBe('true')
    expect(fact(m, 'b.refused', 'data-start="now"')).toBe('Refused: its library is of ABI 2, not 1')
    expect(fact(m, 'b.refused', 'data-start="next"')).toBe('Loads it')
    // The version installed is the heading's; another is said with its start.
    expect(row(m, 'c.newer').querySelector('.version')?.textContent).toBe('0.2.0')
    expect(fact(m, 'c.newer', 'data-start="now"')).toBe('Loaded, version 0.1.0')
    expect(fact(m, 'c.newer', 'data-start="next"')).toBe('Loads it')
  })

  it('say the guard that refused one, as a start says it', async () => {
    const refused = loaded('a.refused', 'Refused', '0.1.0', {
      version: '0.1.0',
      does: 'refused',
      guard: 'platform',
      why: 'its library is for Linux',
    })
    refused.refusedNext = refused.now
    const m = await open(serving([refused]))
    await until(() =>
      expect(fact(m, 'a.refused', 'data-start="now"')).toBe(
        'Refused by its platform guard: its library is for Linux',
      ),
    )
    expect(row(m, 'a.refused').querySelector('[data-start="next"]')).toBeNull()
  })

  it('say when none is installed, while they are read, and when they can’t be', async () => {
    const said = (m: MountedSection) =>
      words(
        m.find(
          '[aria-labelledby="extensions-installed"] .said, [aria-labelledby="extensions-installed"] .notice',
        ),
      )
    let m = await open(serving([]))
    await until(() => expect(said(m)).toBe('No package is installed.'))
    m.unmount()
    mounted.splice(0)
    // Each of the three is needed: while one is read, they are being read.
    const reading = serving()
    reading.server.routes.set('GET /api/v1/extensions/pending', () => never())
    m = await open(reading)
    await until(() => expect(said(m)).toBe('Reading the packages…'))
    m.unmount()
    mounted.splice(0)
    const service = serving()
    const key = 'GET /api/v1/extensions/plan'
    const plan = service.server.routes.get(key)!
    service.server.routes.set(key, () => json({ detail: 'the plan isn’t there' }, 503))
    m = await open(service)
    const shown = () => m.find('[aria-labelledby="extensions-installed"] .notice')
    await until(() =>
      expect(notice(shown())).toEqual({
        title: 'Failed: Couldn’t read the packages',
        text: 'the plan isn’t there Try again',
      }),
    )
    service.server.routes.set(key, plan)
    button('Try again').click()
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
  })

  it('are read every 5 s, none of their properties being observed', async () => {
    const service = serving()
    const m = await open(service)
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
    const before = service.reads('extensions', 'installed')
    service.packages[0]!.state = { ...service.packages[0]!.state!, enabled: false }
    service.sync()
    // Every 5 s, as the section says, whatever its constant's name.
    await vi.advanceTimersByTimeAsync(5_000)
    await until(() => expect(fact(m, NUMBERS, 'data-start="next"')).toBe('Leaves it disabled'))
    expect(service.reads('extensions', 'installed')).toBeGreaterThan(before)
    expect(service.observed('extensions')).toBe(false)
  })
})

describe('a package changed', () => {
  it('is disabled, then enabled again, each read again at once', async () => {
    const service = serving()
    const m = await open(service)
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
    button('Disable Numbers').click()
    await until(() => expect(fact(m, NUMBERS, 'data-start="next"')).toBe('Leaves it disabled'))
    expect(service.server.requests('POST /api/v1/extensions/disable').map((r) => r.body)).toEqual([
      JSON.stringify({ id: NUMBERS }),
    ])
    expect(row(m, NUMBERS).querySelector('.waits')?.textContent).toBe('Waits for a restart')
    expect(changes(m, NUMBERS)[0]?.[0]).toBe('Enable')
    button('Enable Numbers').click()
    await until(() => expect(row(m, NUMBERS).querySelector('[data-start="next"]')).toBeNull())
    expect(row(m, NUMBERS).querySelector('.waits')).toBeNull()
  })

  it('is removed, keeping its name, and kept again', async () => {
    const service = serving()
    const m = await open(service)
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
    button('Remove Numbers').click()
    await until(() => expect(fact(m, NUMBERS, 'data-start="next"')).toBe('Removes it'))
    // The server reads no manifest of one whose removal is asked: its name is as it was.
    expect(service.values.extensions!.installed).toMatchObject([{ manifest: null }])
    expect(row(m, NUMBERS).querySelector('h4')?.textContent).toBe('Numbers')
    expect(changes(m, NUMBERS)).toEqual([['Keep', 'keep', 'outlined']])
    button('Keep Numbers').click()
    await until(() => expect(row(m, NUMBERS).querySelector('[data-start="next"]')).toBeNull())
    // Keep is enable, which withdraws the removal.
    expect(service.server.requests('POST /api/v1/extensions/enable')).toHaveLength(1)
    expect(changes(m, NUMBERS)).toEqual([
      ['Disable', 'disable', 'outlined'],
      ['Remove', 'remove', 'danger'],
    ])
  })

  it('is refused by its package, in the server’s words, until the next change', async () => {
    const service = serving([loaded(NUMBERS, 'Numbers'), loaded(BETA, 'Beta')])
    service.refusing.set('disable', 'not_found: no package org.example.numbers is installed')
    const m = await open(service)
    await until(() => expect(listed(m)).toEqual([BETA, NUMBERS]))
    button('Disable Numbers').click()
    await until(() =>
      expect(row(m, NUMBERS).querySelector('[role="alert"]')?.textContent?.trim()).toBe(
        'Refused: not_found: no package org.example.numbers is installed',
      ),
    )
    expect(row(m, BETA).querySelector('[role="alert"]')).toBeNull()
    service.refusing.clear()
    button('Disable Beta').click()
    await until(() => expect(m.all('.rows [role="alert"]')).toHaveLength(0))
  })

  it('one at a time', async () => {
    const service = serving([loaded(NUMBERS, 'Numbers'), loaded(BETA, 'Beta')])
    const m = await open(service)
    await until(() => expect(listed(m)).toEqual([BETA, NUMBERS]))
    let go: () => void = () => undefined
    const answer = service.server.routes.get('POST /api/v1/extensions/disable') as (
      request: unknown,
    ) => Response
    service.server.routes.set(
      'POST /api/v1/extensions/disable',
      (request: unknown) =>
        new Promise<Response>((resolve) => (go = () => resolve(answer(request)))),
    )
    button('Disable Numbers').click()
    const all = () => m.all<HTMLButtonElement>('button[data-change]')
    await until(() => expect(all().every((b) => b.disabled)).toBe(true))
    go()
    await until(() => expect(all().every((b) => !b.disabled)).toBe(true))
    expect(fact(m, NUMBERS, 'data-start="next"')).toBe('Leaves it disabled')
  })
})

describe('a package uploaded', () => {
  /** The upload's part. */
  const part = (m: MountedSection) => m.find('[aria-labelledby="extensions-install"]')
  /** What the part's notices say: installed, or not. */
  const said = (m: MountedSection) => [...part(m).querySelectorAll('.notice')].map(notice)

  it('is chosen as a .tetx, sent, and said installed by its name; it waits for the next start', async () => {
    const service = serving([])
    const m = await open(service)
    await until(() => expect(m.find('input[data-package]').getAttribute('accept')).toBe('.tetx'))
    expect(words(part(m))).toContain('of 2 GiB at most')
    const install = () => button('Install it', part(m))
    expect(install().disabled).toBe(true)
    service.installs(since(NUMBERS, 'Numbers'))
    const file = tetx()
    await choose(m, file)
    await until(() => expect(install().disabled).toBe(false))
    install().click()
    await until(() =>
      expect(said(m)).toEqual([
        { title: 'Done: Installed', text: 'Numbers 0.1.0 is installed, for the next start.' },
      ]),
    )
    expect(service.uploads).toHaveLength(1)
    expect(service.uploads[0]?.bytes).toBe(file)
    expect(service.uploads[0]?.headers.get('Content-Type')).toBe('application/octet-stream')
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
    expect(row(m, NUMBERS).querySelector('.waits')?.textContent).toBe('Waits for a restart')
    expect(words(m.find('[data-reason]'))).toBe(
      'org.example.numbers 0.1.0 is installed: it loads at the next start.',
    )
  })

  it('may be the same again, which changes nothing, and is said so', async () => {
    const service = serving([loaded(NUMBERS, 'Numbers')])
    const m = await open(service)
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
    service.installs(loaded(NUMBERS, 'Numbers'), false)
    await choose(m, tetx())
    await until(() => expect(button('Install it', part(m)).disabled).toBe(false))
    button('Install it', part(m)).click()
    await until(() =>
      expect(said(m)).toEqual([
        { title: 'Done: Installed', text: 'Numbers 0.1.0 was installed already: nothing changed.' },
      ]),
    )
  })

  it('replaces one installed by another version, at the next start', async () => {
    const service = serving([loaded(NUMBERS, 'Numbers')])
    const m = await open(service)
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
    service.installs(loaded(NUMBERS, 'Numbers', '0.2.0', { version: '0.1.0', does: 'load' }))
    await choose(m, tetx('numbers-0.2.0.tetx'))
    await until(() => expect(button('Install it', part(m)).disabled).toBe(false))
    button('Install it', part(m)).click()
    await until(() => expect(row(m, NUMBERS).querySelector('.version')?.textContent).toBe('0.2.0'))
    expect(fact(m, NUMBERS, 'data-start="now"')).toBe('Loaded, version 0.1.0')
    expect(fact(m, NUMBERS, 'data-start="next"')).toBe('Loads it')
  })

  it('is refused in the server’s words, naming its guard; the next choice clears it', async () => {
    const service = serving([])
    service.refusesUploads('zip', 'the package isn’t a ZIP that can be read from its first byte')
    const m = await open(service)
    await choose(m, tetx('notes.tetx'))
    await until(() => expect(button('Install it', part(m)).disabled).toBe(false))
    button('Install it', part(m)).click()
    const refused = await until(() => {
      const found = part(m).querySelector<HTMLElement>('.notice[data-guard]')
      expect(found).not.toBeNull()
      return found!
    })
    expect(refused.dataset.guard).toBe('zip')
    expect(refused.getAttribute('role')).toBe('alert')
    expect(notice(refused)).toEqual({
      title: 'Failed: The package wasn’t installed',
      text: 'the package is refused by its zip guard: the package isn’t a ZIP that can be read from its first byte',
    })
    await choose(m, tetx())
    await until(() => expect(said(m)).toEqual([]))
  })

  it('too large is said, and not sent', async () => {
    const service = serving([])
    service.values.extensions!.upload = { href: '/api/v1/extensions/packages', limit: 1024 }
    const m = await open(service)
    await choose(m, tetx('big.tetx', 4096))
    await until(() => expect(button('Install it', part(m)).disabled).toBe(false))
    button('Install it', part(m)).click()
    await until(() =>
      expect(said(m)).toEqual([
        {
          title: 'Failed: The package wasn’t installed',
          text: 'big.tetx holds 4 KiB: a package may hold 1 KiB at most.',
        },
      ]),
    )
    expect(service.uploads).toHaveLength(0)
  })

  it('may be given up, and nothing is said', async () => {
    const service = serving([])
    service.uploadAnswer = () => never()
    const m = await open(service)
    await choose(m, tetx())
    await until(() => expect(button('Install it', part(m)).disabled).toBe(false))
    button('Install it', part(m)).click()
    await until(() => expect(button('Installing…', part(m)).disabled).toBe(true))
    expect(m.find<HTMLInputElement>('input[data-package]').disabled).toBe(true)
    button('Give up', part(m)).click()
    await until(() => expect(button('Install it', part(m)).disabled).toBe(false))
    // Given up is no failure: nothing is said, now or once what was waiting is done.
    await vi.advanceTimersByTimeAsync(0)
    expect(said(m)).toEqual([])
  })

  it('isn’t offered where the microscope takes none', async () => {
    const m = await open(serving([], { upload: false }))
    await until(() =>
      expect(words(part(m).querySelector('.said'))).toBe('This microscope takes no packages.'),
    )
    expect(part(m).querySelector('input')).toBeNull()
  })
})

describe('what waits for the next start', () => {
  /** The restart's notice. */
  const restart = (m: MountedSection) => m.find('.restart')
  /** A package installed since this start, waiting. */
  const waiting = () => serving([since(NUMBERS, 'Numbers')])

  it('is each package’s reason, and where the restart can’t be asked for here, why', async () => {
    const m = await open(waiting())
    await until(() => expect(m.all('[data-reason]')).toHaveLength(1))
    expect(notice(restart(m).querySelector('.notice')).title).toBe('Warning: Waiting for a restart')
    expect(m.all('[data-reason]').map(words)).toEqual([
      'org.example.numbers 0.1.0 is installed: it loads at the next start.',
    ])
    expect(words(restart(m).querySelector('[data-unavailable]'))).toBe(
      'The service can’t be restarted from here: the server runs in a console, not as the service `Tetera`, which isn’t installed: restart it where it runs.',
    )
    expect(restart(m).querySelector('button')).toBeNull()
    expect(restart(m).querySelector('a')).toBeNull()
  })

  it('is nothing when nothing waits', async () => {
    const m = await open(serving())
    await until(() => expect(listed(m)).toEqual([NUMBERS]))
    expect(m.all('.restart')).toHaveLength(0)
  })

  it('says to restart the service where it runs, where there is no power', async () => {
    const service = new ExtensionsService({ power: false })
    service.packages = [since(NUMBERS, 'Numbers')]
    service.sync()
    const m = await open(service)
    await until(() =>
      expect(words(restart(m).querySelector('.offer'))).toBe(
        'Restart the service where it runs, and they take effect.',
      ),
    )
  })

  it('offers the restart where power can, asks first, and says a dry run', async () => {
    const service = waiting()
    service.values.power!.actions = powerActions('available')
    const m = await open(service)
    const offered = await until(() => button('Restart the service…', restart(m)))
    offered.click()
    const dialog = await until(() => m.find('[role="dialog"]'))
    expect(words(dialog)).toContain(
      'Restarts Tetera’s service: unfinished work is cancelled, and it is back in seconds.',
    )
    expect(words(dialog)).toContain(
      'Power’s dry run is on: nothing is restarted, and it is logged.',
    )
    expect(dialog.querySelector('pre')?.textContent).toBe(
      'powershell.exe -NoProfile -Command Restart-Service -Name Tetera',
    )
    // Cancelled: nothing asked.
    button('Cancel', dialog).click()
    await until(() => expect(m.all('[role="dialog"]')).toHaveLength(0))
    expect(service.server.requests('POST /api/v1/power/request')).toHaveLength(0)
    button('Restart the service…', restart(m)).click()
    button('Restart', await until(() => m.find('[role="dialog"]'))).click()
    await until(() => expect(m.all('[role="dialog"]')).toHaveLength(0))
    const ran = m.find('.restart .said-live .notice')
    expect(notice(ran).title).toBe('Note: A dry run')
    expect(words(ran.querySelector('.text p'))).toBe(
      'Power’s dry run is on, so nothing was restarted. It would have run:',
    )
    expect(ran.querySelector('pre')?.textContent).toBe(
      'restart, confirmed with a1b2c3d4e5f60718293a4b5c6d7e8f90',
    )
  })

  it('links to the Power tab, which can force the restart, where the restart is offered', async () => {
    const service = waiting()
    service.values.power!.actions = powerActions('available')
    const m = await open(service)
    await until(() => button('Restart the service…', restart(m)))
    expect(words(restart(m).querySelector('.elsewhere'))).toBe(
      'Or restart it from the Power tab, which can force it past a hardware job.',
    )
    restart(m).querySelector<HTMLAnchorElement>('.elsewhere a')!.click()
    await until(() => expect(m.router.currentRoute.value.name).toBe('power'))
  })

  it('says a refusal in the dialog, in power’s words', async () => {
    const service = waiting()
    service.values.power!.actions = powerActions('available')
    service.powerRefusal = 'busy: restart_service waits for the job `A scan`, running'
    const m = await open(service)
    ;(await until(() => button('Restart the service…', restart(m)))).click()
    const dialog = await until(() => m.find('[role="dialog"]'))
    button('Restart', dialog).click()
    await until(() =>
      expect(words(dialog.querySelector('[role="alert"]'))).toBe(
        'It wasn’t restarted: busy: restart_service waits for the job `A scan`, running',
      ),
    )
    expect(service.server.requests('POST /api/v1/power/confirm')).toHaveLength(0)
  })

  it('reads power’s actions again once the connection is back, the newest read winning', async () => {
    const service = waiting()
    const held: ((actions: PowerActions) => void)[] = []
    service.server.routes.set(
      'GET /api/v1/power/actions',
      () => new Promise<Response>((answer) => held.push((actions) => answer(json(actions)))),
    )
    const m = await open(service)
    await until(() => expect(held).toHaveLength(1))
    const connection = useConnectionStore(m.pinia)
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(held).toHaveLength(2))
    held[1]!(powerActions('available'))
    await until(() => button('Restart the service…', restart(m)))
    // The first read's answer comes last: it changes nothing.
    held[0]!(powerActions('unavailable'))
    await vi.advanceTimersByTimeAsync(0)
    expect(restart(m).querySelector('[data-unavailable]')).toBeNull()
    expect(button('Restart the service…', restart(m))).toBeDefined()
  })

  it('says a restart is under way until the connection is back', async () => {
    const service = waiting()
    service.values.power!.actions = powerActions('available')
    service.confirmAnswer = () => {
      service.server.kill()
      throw new TypeError('Failed to fetch')
    }
    const m = await open(service)
    ;(await until(() => button('Restart the service…', restart(m)))).click()
    button('Restart', await until(() => m.find('[role="dialog"]'))).click()
    await until(() =>
      expect(notice(m.find('.restart .said-live .notice'))).toEqual({
        title: 'Note: Restarting',
        text: 'The service is restarting. The app connects again once it is back.',
      }),
    )
    const connection = useConnectionStore(m.pinia)
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    service.start()
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(connection.state).toBe('connected'))
    await until(() => expect(m.all('.restart')).toHaveLength(0))
    await until(() => expect(fact(m, NUMBERS, 'data-start="now"')).toBe('Loaded'))
  })
})

describe('the live view’s node', () => {
  /** The live node's part. */
  const part = (m: MountedSection) => m.find('[aria-labelledby="extensions-live-node"]')
  /** What the part says the live view runs. */
  const runs = (m: MountedSection) => words(m.find('[data-live-node]'))

  it('is none at first; the first node offered is drawn as a form, and used', async () => {
    const service = serving()
    const m = await open(service)
    await until(() => expect(runs(m)).toBe('The live view runs no node.'))
    expect(control<HTMLElement>(part(m), 'Node').textContent?.trim()).toBe('tetera.crop 1.0.0')
    expect(words(part(m))).toContain(
      'The part of an image inside a rectangle. From tetera.pipeline.',
    )
    for (const [label, value] of [
      ['X', '0'],
      ['Y', '0'],
      ['Width', '64'],
      ['Height', '48'],
    ]) {
      const input = control(part(m), label!)
      input.value = value!
      input.dispatchEvent(new Event('input', { bubbles: true }))
      input.dispatchEvent(new Event('change', { bubbles: true }))
      press(input, 'Enter')
    }
    expect(button('Clear', part(m)).disabled).toBe(true)
    button('Use it', part(m)).click()
    await until(() =>
      expect(runs(m)).toBe(
        'The live view runs tetera.crop 1.0.0, by tetera.pipeline: x 0, y 0, width 64, height 48.',
      ),
    )
    expect(service.writes('preview', 'live_node')).toEqual([
      { node: 'tetera.crop', parameters: { x: 0, y: 0, width: 64, height: 48 } },
    ])
    expect(button('Clear', part(m)).disabled).toBe(false)
  })

  it('starts from the node the live view runs, and is cleared by its reset', async () => {
    const service = serving()
    service.values.preview!.live_node = {
      node: 'tetera.crop',
      parameters: { x: 1, y: 2, width: 30, height: 40 },
    }
    const m = await open(service)
    await until(() => expect(runs(m)).toContain('x 1, y 2, width 30, height 40'))
    expect(control(part(m), 'Width').value).toBe('30')
    button('Clear', part(m)).click()
    await until(() => expect(runs(m)).toBe('The live view runs no node.'))
    expect(service.server.requests('POST /api/v1/preview/live_node/reset')).toHaveLength(1)
    expect(service.writes('preview', 'live_node')).toEqual([])
  })

  it('is refused by the preview, each problem said by its parameter', async () => {
    const service = serving()
    service.refuse(
      'preview',
      'live_node',
      'recipe `preview` has 2 problems: node `live`, parameters at `/x`: it is missing; node `live`, parameters at `/z`: `z` isn’t one it takes',
    )
    const m = await open(service)
    await until(() => expect(runs(m)).toBe('The live view runs no node.'))
    button('Use it', part(m)).click()
    const listed = await until(() => {
      const found = part(m).querySelector('.problems')
      expect(found).not.toBeNull()
      return found!
    })
    expect(words(listed.querySelector('p'))).toBe('The preview refused it:')
    expect([...listed.querySelectorAll('li')].map(words)).toEqual(['z: `z` isn’t one it takes'])
    const x = control(part(m), 'X')
    const error = document.getElementById(
      x.getAttribute('aria-describedby')?.split(' ').at(-1) ?? '',
    )
    expect(error?.textContent?.trim()).toBe('it is missing')
    expect(x.getAttribute('aria-invalid')).toBe('true')
    expect(runs(m)).toBe('The live view runs no node.')
  })

  it('takes a node of another schema as JSON, said when it isn’t', async () => {
    const service = serving()
    const m = await open(service)
    await until(() => expect(runs(m)).toBe('The live view runs no node.'))
    await chooseIn(m, 'Node', 'tetera.display 1.0.0')
    const area = control<HTMLTextAreaElement>(part(m), 'Its parameters, as JSON')
    expect(area.value).toBe('{}')
    area.value = '{"levels": '
    area.dispatchEvent(new Event('input', { bubbles: true }))
    button('Use it', part(m)).click()
    await until(() =>
      expect(part(m).querySelector('textarea + .hint + .error')?.textContent).toMatch(
        /^\s*This isn’t JSON: /,
      ),
    )
    expect(service.writes('preview', 'live_node')).toEqual([])
    area.value = '{"levels": [{"black": 0, "white": 255}]}'
    area.dispatchEvent(new Event('input', { bubbles: true }))
    button('Use it', part(m)).click()
    await until(() => expect(runs(m)).toContain('tetera.display'))
    expect(service.writes('preview', 'live_node')).toEqual([
      { node: 'tetera.display', parameters: { levels: [{ black: 0, white: 255 }] } },
    ])
  })

  it('says why a node was taken out, as the preview tells it', async () => {
    const service = serving()
    const m = await open(service)
    await until(() => expect(service.observed('preview')).toBe(true))
    service.tell('preview', 'live_node_error', {
      node: 'org.example.blur',
      error: 'node `live` (org.example.blur): it failed on a frame',
    })
    await until(() =>
      expect(notice(part(m).querySelector('.notice'))).toEqual({
        title: 'Warning: The node was taken out',
        text: 'org.example.blur: node `live` (org.example.blur): it failed on a frame',
      }),
    )
    service.tell('preview', 'live_node_error', null)
    await until(() => expect(part(m).querySelector('.notice')).toBeNull())
  })

  it('says where no node can run, and where there is no live view', async () => {
    const service = serving()
    service.values.preview!.live_nodes = []
    let m = await open(service)
    await until(() => expect(words(part(m))).toContain('No node can run in the live view.'))
    m.unmount()
    mounted.splice(0)
    m = await open(serving([], { preview: false }))
    await until(() =>
      expect(words(part(m).querySelector('.said'))).toBe('This microscope has no live view.'),
    )
  })
})
