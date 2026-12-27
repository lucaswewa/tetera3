// The Logging tab (P1.21), after microscope's test of its Logging page and Tetera's of its own:
// the newest groups first, at Info and above, each with its most severe level; a group opened,
// and all of them; another level, read again; ten groups to a page, a later page held still while
// the log grows; the tail followed, its gaps filled, what the ring holds that the tail missed
// asked for, what it brought while the first page was asked taken once; a new run read from its
// start; older records read as the pages go back; what can't be read, said; and the log's files.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { LONGEST_CONTACT_RETRY, useConnectionStore } from '../../api'
import { timeUntil } from '../../api/testing'
import { press, until } from '../../ui/testing'
import Logging from '../../views/Logging.vue'
import { SystemThings, mountWith, type Mounted } from '../status/testing'
import { LATE, RING_EVERY } from './reader'

const mounted: Mounted[] = []

/**
 * The limit of the test of the pages, which reads and draws more than a thousand records: about
 * 1 s on its own, it took 10.5 s once among the whole suite while four phases built, past
 * Vitest's own 5 s, though each of its checks came within `until`'s bound. A safety net, never a
 * measure: what it waits for, it waits for with `until`.
 */
const PAGES_LIMIT = 30_000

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
  // A test given the token kept it in the page's storage, as the browser does.
  localStorage.clear()
})

function open(service: SystemThings): Mounted {
  const m = mountWith(service, Logging)
  mounted.push(m)
  return m
}

/** A server's log, the oldest first: its start, two invocations, the camera between them. */
function logged(service: SystemThings): void {
  const autofocus = ['a1', 'autofocus', 'fast_autofocus'] as const
  const sequence = ['b2', 'sequence', 'run_sequence'] as const
  service.log('info', 'tetera_server', 'the configuration is read')
  service.log('info', 'tetera_server::assembly', 'serving 9 Things on http://127.0.0.1:5000')
  service.log('debug', 'tetera_sim_camera', 'streaming started')
  service.log('debug', 'tetera_sim_camera', 'frame 1 encoded')
  service.log('info', 'tetera_autofocus', 'sweeping 400 steps', { invocation: autofocus })
  service.log('debug', 'tetera_sim_camera', 'frame 2 encoded')
  service.log('warn', 'tetera_autofocus', 'no clear peak', { invocation: autofocus })
  service.log('info', 'teta_wot::things', 'running run_sequence', { invocation: sequence })
  service.log('warn', 'tetera_sequence', 'skipped 4 time points', {
    invocation: sequence,
    fields: { skipped: '4', of: '20' },
  })
  service.log('error', 'teta_wot::things', 'the captures can’t be saved', { invocation: sequence })
  service.log('info', 'teta_wot::things', 'the lock was busy: it didn’t run', {
    invocation: ['c3'],
  })
  service.log('info', 'tetera_server::assembly', 'stopping')
}

const groups = (m: Mounted) => m.all<HTMLDetailsElement>('details.group')
const summaries = (m: Mounted) =>
  groups(m).map((group) => [
    group.querySelector('.group-title')?.textContent,
    group.querySelector('summary .log-level .word')?.textContent,
  ])
const titles = (m: Mounted) =>
  groups(m).map((group) => group.querySelector('.group-title')?.textContent)
const messages = (group: Element) =>
  [...group.querySelectorAll('.record .message')].map((one) => one.textContent)
const firstMessage = (m: Mounted) => {
  const first = groups(m)[0]
  return first === undefined ? undefined : messages(first)[0]
}
/** The button whose text is `label`. */
const button = (m: Mounted, label: string) => {
  const found = m.all<HTMLButtonElement>('button').find((b) => b.textContent?.trim() === label)
  if (found === undefined) throw new Error(`no button ${label}`)
  return found
}
const nothing = (m: Mounted) => m.all('[data-nothing]')[0]?.textContent?.trim()

/** Chooses `word` as the least level. */
async function chooseLevel(m: Mounted, word: string): Promise<void> {
  press(m.find('.level [role="combobox"]'), 'Enter')
  const option = await until(() => {
    const found = m.all('[role="option"]').find((one) => one.textContent?.trim() === word)
    expect(found, word).toBeDefined()
    return found
  })
  option?.click()
  await until(() => expect(m.find('.level [role="combobox"]').textContent?.trim()).toBe(word))
}

/** The service's work done, on the fake clock, for what should stay as it is. */
async function settled(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0)
  await nextTick()
  await vi.advanceTimersByTimeAsync(0)
}

describe('the Logging tab', () => {
  it('shows the newest groups first, at Info and above, each with its most severe level', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    const heading = m.find('h1')
    expect(heading.textContent).toBe('Logging')
    expect(m.find('section.logging').getAttribute('aria-labelledby')).toBe(heading.id)
    await until(() =>
      expect(summaries(m)).toEqual([
        ['tetera_server::assembly', 'Info'],
        ['Invocation c3', 'Info'],
        ['sequence.run_sequence', 'Error'],
        ['autofocus.fast_autofocus', 'Warning'],
        ['tetera_server::assembly', 'Info'],
        ['tetera_server', 'Info'],
      ]),
    )
    expect(service.searches()[0]).toEqual({ level: 'info', limit: 1000 })
    expect(groups(m)[2]?.querySelector('.meta')?.textContent).toMatch(/ · 3 records$/)
    expect(groups(m)[1]?.querySelector('.meta')?.textContent).toMatch(/ · 1 record$/)
    expect(m.find('.showing').textContent).toBe('9 records at Info or above')
    // Each level's icon is in its colour, beside its word.
    const error = groups(m)[2]?.querySelector<HTMLElement>('summary .log-level .mark')
    expect(error?.style.color).toBe('var(--danger)')
    expect(error?.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true')
  })

  it('opens a group to show its records, and expands and collapses them all', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    const sequence = groups(m)[2]
    expect(sequence?.open).toBe(false)
    sequence!.open = true
    sequence!.dispatchEvent(new Event('toggle'))
    const records = [...(sequence?.querySelectorAll<HTMLElement>('.record') ?? [])]
    expect(records.map((one) => one.dataset.level)).toEqual(['info', 'warn', 'error'])
    expect(messages(sequence!)).toEqual([
      'running run_sequence',
      'skipped 4 time points',
      'the captures can’t be saved',
    ])
    // An invocation's records say where each came from, and their fields.
    expect(records.map((one) => one.querySelector('.target')?.textContent)).toEqual([
      'teta_wot::things',
      'tetera_sequence',
      'teta_wot::things',
    ])
    const fields = [...(records[1]?.querySelectorAll('.fields div') ?? [])].map((one) => [
      one.querySelector('dt')?.textContent,
      one.querySelector('dd')?.textContent,
    ])
    expect(fields).toEqual([
      ['skipped', '4'],
      ['of', '20'],
    ])
    expect(records[0]?.querySelector('time')?.getAttribute('datetime')).toMatch(/^2026-12-23T/)
    // A run from one target says none: its title does.
    expect(groups(m)[0]?.querySelector('.target')).toBeNull()

    button(m, 'Expand all').click()
    await until(() => expect(groups(m).every((group) => group.open)).toBe(true))
    button(m, 'Collapse all').click()
    await until(() => expect(groups(m).some((group) => group.open)).toBe(false))
  })

  it('reads the log again at another level, and says when nothing is left', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    await chooseLevel(m, 'Warning')
    await until(() =>
      expect(summaries(m)).toEqual([
        ['sequence.run_sequence', 'Error'],
        ['autofocus.fast_autofocus', 'Warning'],
      ]),
    )
    expect(service.searches().at(-1)).toEqual({ level: 'warn', limit: 1000 })
    expect(groups(m)[0]?.querySelector('.meta')?.textContent).toMatch(/ · 2 records$/)
    service.entries = service.entries.filter((one) => one.level !== 'error')
    await chooseLevel(m, 'Error')
    await until(() =>
      expect(nothing(m)).toBe('Nothing at Error or above. Choose a lower level to see more.'),
    )
    expect(groups(m)).toHaveLength(0)
    await chooseLevel(m, 'Debug')
    await until(() => expect(groups(m)).toHaveLength(8))
  })

  it('follows the log as it grows, at its level', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    await until(() => expect(service.followingLog).toBe(true))
    const asked = service.searches().length
    service.log('warn', 'tetera_sim_stage', 'the stage is warm')
    service.log('debug', 'tetera_sim_stage', 'a detail at Debug')
    service.log('info', 'tetera_sim_stage', 'the stage is cool again')
    await until(() => expect(titles(m)[0]).toBe('tetera_sim_stage'))
    expect(messages(groups(m)[0]!)).toEqual(['the stage is warm', 'the stage is cool again'])
    expect(groups(m)[0]?.querySelector('summary .word')?.textContent).toBe('Warning')
    // Nothing missed, so nothing asked for.
    expect(service.searches()).toHaveLength(asked)
  })

  it('fills a gap the tail left, from the last record accounted for', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    await until(() => expect(service.followingLog).toBe(true))
    const last = service.lastSeq
    service.log('info', 'tetera_sim_stage', 'missed one', {}, true)
    service.log('info', 'tetera_sim_stage', 'missed two', {}, true)
    service.log('info', 'tetera_sim_stage', 'heard')
    await until(() =>
      expect(messages(groups(m)[0]!)).toEqual(['missed one', 'missed two', 'heard']),
    )
    expect(service.searches().at(-1)).toEqual({ level: 'info', after: last, limit: 1000 })
    expect(m.all('.record[data-seq]').length).toBe(m.all('.record').length)
    const seqs = m.all<HTMLElement>('.record').map((one) => one.dataset.seq)
    expect(new Set(seqs).size).toBe(seqs.length)
  })

  it('asks for the records the ring holds that the tail hasn’t brought a second later', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    await until(() => expect(service.followingLog).toBe(true))
    const asked = service.searches().length
    service.log('error', 'tetera_sim_camera', 'the end of a burst, dropped', {}, true)
    await vi.advanceTimersByTimeAsync(RING_EVERY)
    await until(() => expect(service.reads('logs/ring')).toBeGreaterThan(1))
    expect(service.searches()).toHaveLength(asked)
    await vi.advanceTimersByTimeAsync(LATE)
    await until(() => expect(firstMessage(m)).toBe('the end of a burst, dropped'))
    expect(service.searches()).toHaveLength(asked + 1)
  })

  it('takes once what the tail brought while the first page was asked for', async () => {
    const service = new SystemThings()
    logged(service)
    const release = service.hold('search')
    const m = open(service)
    await until(() => expect(service.searches()).toHaveLength(1))
    expect(m.all('.empty').map((one) => one.textContent)).toContain('Reading the log…')
    // Asked for at 12: these come in the tail, the first page doesn't have them.
    service.log('info', 'tetera_sim_stage', 'while asked, one')
    service.log('info', 'tetera_sim_stage', 'while asked, two')
    await settled()
    expect(groups(m)).toHaveLength(0)
    release()
    await until(() => expect(groups(m)).toHaveLength(7))
    expect(messages(groups(m)[0]!)).toEqual(['while asked, one', 'while asked, two'])
    // The tail opened while the page was asked for: what came between them is asked for after.
    await until(() =>
      expect(service.searches()).toEqual([
        { level: 'info', limit: 1000 },
        { level: 'info', after: service.lastSeq, limit: 1000 },
      ]),
    )
    expect(messages(groups(m)[0]!)).toEqual(['while asked, one', 'while asked, two'])
  })

  it('reads the first page at once, though the tail’s stream opens only at its first record', async () => {
    const service = new SystemThings()
    logged(service)
    // As a proxy may hold a stream's answer until the service first sends on it.
    const release = service.hold('logs/events')
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    expect(service.followingLog).toBe(false)
    expect(service.searches()).toEqual([{ level: 'info', limit: 1000 }])
    // Logged before the tail is open: asked for once it opens.
    const before = service.log('info', 'tetera_sim_stage', 'before the tail opened')
    release()
    await until(() => expect(service.followingLog).toBe(true))
    await until(() => expect(firstMessage(m)).toBe('before the tail opened'))
    expect(service.searches().at(-1)).toEqual({ level: 'info', after: before.seq - 1, limit: 1000 })
    service.log('info', 'tetera_api_devices::stage', 'in the tail')
    await until(() => expect(firstMessage(m)).toBe('in the tail'))
  })

  it('shows ten groups to a page, a later one held still while the log grows', async () => {
    const service = new SystemThings()
    // 25 groups: records from two targets in turn.
    for (let i = 0; i < 25; i += 1) service.log('info', `target::${i % 2}`, `m${i}`)
    const m = open(service)
    await until(() => expect([groups(m).length, firstMessage(m)]).toEqual([10, 'm24']))
    expect(m.find('.page').textContent).toBe('Page 1 of 3')
    expect(button(m, 'Newer').disabled).toBe(true)
    button(m, 'Older').click()
    await until(() => expect([groups(m).length, firstMessage(m)]).toEqual([10, 'm14']))
    // Held: what comes doesn't move the page, but is counted.
    expect(m.find('[data-held] [role="status"]').textContent).toBe(
      'Held at this page: nothing newer yet.',
    )
    service.log('info', 'target::0', 'm25')
    service.log('info', 'target::1', 'm26')
    await until(() =>
      expect(m.find('[data-held] [role="status"]').textContent).toBe(
        'Held at this page: 2 newer records.',
      ),
    )
    expect(firstMessage(m)).toBe('m14')
    button(m, 'Older').click()
    await until(() => expect([groups(m).length, firstMessage(m)]).toEqual([5, 'm4']))
    expect(button(m, 'Older').disabled).toBe(true)
    // The focus goes to the new page's first group, not with the button that turned off.
    await until(() => expect(document.activeElement).toBe(m.find('details.group summary')))
    button(m, 'Show the newest').click()
    await until(() => expect(firstMessage(m)).toBe('m26'))
    expect(m.all('[data-held]')).toHaveLength(0)
    await until(() => expect(document.activeElement).toBe(m.find('details.group summary')))
    // Another level starts again from the first page.
    button(m, 'Older').click()
    await until(() => expect(m.find('.page').textContent).toBe('Page 2 of 3'))
    await chooseLevel(m, 'Debug')
    await until(() => expect(m.find('.page').textContent).toBe('Page 1 of 3'))
    expect(firstMessage(m)).toBe('m26')
  })

  it(
    'reads older records, a page at a time, as the pages go back',
    { timeout: PAGES_LIMIT },
    async () => {
      const service = new SystemThings()
      // Eleven groups of a hundred records: the first page asked for has ten of them.
      for (let group = 0; group < 11; group += 1) {
        for (let i = 0; i < 100; i += 1) service.log('info', `target::${group}`, `g${group} r${i}`)
      }
      const m = open(service)
      await until(() => expect(groups(m)).toHaveLength(10))
      // The page has no room for another, so whether there are older is read at once.
      await until(() => expect(m.find('.page').textContent).toBe('Page 1 of 2'))
      const searches = service.searches()
      expect(searches[0]).toEqual({ level: 'info', limit: 1000 })
      expect(searches).toContainEqual({ level: 'info', before: 101, limit: 1000 })
      button(m, 'Older').click()
      await until(() => expect(titles(m)).toEqual(['target::0']))
      expect(groups(m)[0]?.querySelector('.meta')?.textContent).toMatch(/ · 100 records$/)
    },
  )

  it('reads the log again from its start when the server began a new run', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    await until(() => expect(service.followingLog).toBe(true))
    const connection = useConnectionStore()
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    // More records in the new run than the old had: its numbers alone wouldn't tell.
    service.newRun()
    for (let i = 1; i <= 15; i += 1) service.log('info', 'tetera_server', `second run, ${i}`)
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(titles(m)).toEqual(['tetera_server']))
    expect(messages(groups(m)[0]!)).toHaveLength(15)
    expect(firstMessage(m)).toBe('second run, 1')
  })

  it('reads again from its start, on the ring’s numbers, where nothing says when the run began', async () => {
    const service = new SystemThings(['status', 'logs'])
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    service.newRun()
    service.log('info', 'tetera_server', 'the second run begins', {}, true)
    await vi.advanceTimersByTimeAsync(RING_EVERY)
    await until(() => expect(titles(m)).toEqual(['tetera_server']))
    expect(firstMessage(m)).toBe('the second run begins')
  })

  it('reads again from its start when the tail opens on a new run’s lower numbers', async () => {
    // Nothing says when the run began, and the ring can't be read: what the tail missed, asked
    // for, says it.
    const service = new SystemThings(['status', 'logs'])
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    await until(() => expect(service.followingLog).toBe(true))
    service.failing.set('logs/ring', 'the ring is busy')
    const connection = useConnectionStore()
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    service.newRun()
    service.log('info', 'tetera_server', 'the second run begins')
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(titles(m)).toEqual(['tetera_server']))
    expect(firstMessage(m)).toBe('the second run begins')
  })

  it('reads what the tail missed while its stream was down', async () => {
    const service = new SystemThings()
    logged(service)
    const m = open(service)
    await until(() => expect(groups(m)).toHaveLength(6))
    await until(() => expect(service.followingLog).toBe(true))
    const connection = useConnectionStore()
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    const last = service.lastSeq
    service.log('warn', 'tetera_sim_camera', 'logged while the tail was down')
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(firstMessage(m)).toBe('logged while the tail was down'))
    expect(service.searches()).toContainEqual({ level: 'info', after: last, limit: 1000 })
    expect(groups(m)).toHaveLength(7)
  })

  it('says when the log is empty, and when it has nothing at the level', async () => {
    const service = new SystemThings()
    const m = open(service)
    await until(() => expect(nothing(m)).toBe('The log is empty.'))
    await until(() => expect(service.followingLog).toBe(true))
    service.log('debug', 'tetera_server', 'below the level')
    await until(() =>
      expect(nothing(m)).toBe('Nothing at Info or above. Choose a lower level to see more.'),
    )
  })

  it('says when the service has no log', async () => {
    const service = new SystemThings(['system', 'status'])
    const m = open(service)
    await until(() => expect(m.find('.notice').textContent).toContain('The service has no log'))
    expect(service.searches()).toHaveLength(0)
  })

  it('says why the log couldn’t be read, and reads it on Try again', async () => {
    const service = new SystemThings()
    logged(service)
    service.failing.set('search', 'the ring is locked')
    const m = open(service)
    await until(() => expect(m.find('.notice').textContent).toContain('The log couldn’t be read'))
    expect(m.find('.notice').textContent).toContain('the ring is locked')
    service.failing.delete('search')
    button(m, 'Try again').click()
    await until(() => expect(groups(m)).toHaveLength(6))
    expect(m.all('.notice')).toHaveLength(0)
  })

  it('offers each of the server’s log files to download, or says it keeps none', async () => {
    const service = new SystemThings()
    service.files = [
      ...service.files,
      {
        name: 'tetera-server.previous.log',
        run: 'previous',
        bytes: 1_572_864,
        modified: '2026-12-22T18:00:00Z',
        href: '/api/v1/logs/files/tetera-server.previous.log',
      },
    ]
    logged(service)
    const m = open(service)
    const links = await until(() => {
      const found = m.all<HTMLAnchorElement>('.files a')
      expect(found).toHaveLength(2)
      return found
    })
    expect(
      links.map((link) => [
        link.textContent?.trim(),
        link.getAttribute('href'),
        link.getAttribute('download'),
      ]),
    ).toEqual([
      [
        'This run’s log',
        'http://tetera.test/api/v1/logs/files/tetera-server.log',
        'tetera-server.log',
      ],
      [
        'The run before’s log',
        'http://tetera.test/api/v1/logs/files/tetera-server.previous.log',
        'tetera-server.previous.log',
      ],
    ])
    const said = m.all('.files .file-said').map((one) => one.textContent)
    expect(said[0]).toMatch(/^24 KB, changed /)
    expect(said[1]).toMatch(/^1.5 MB, changed /)
    expect(m.find('.files h2').textContent).toBe('Log files')
    service.files = []
    await vi.advanceTimersByTimeAsync(RING_EVERY)
    await until(() =>
      expect(m.find('[data-no-files]').textContent?.trim()).toBe(
        'The server keeps no log file: it logs to this list alone.',
      ),
    )
    expect(m.all('.files a')).toHaveLength(0)
  })
})

describe('on a microscope that asks for its token', () => {
  const SECRET = 's3cret'
  const FILE = '/api/v1/logs/files/tetera-server.log'

  it('downloads a log file with the token, named as its link names it', async () => {
    const service = new SystemThings()
    service.server.askForToken(SECRET)
    service.client.token.give(SECRET)
    let release = () => {}
    service.server.routes.set(
      `GET ${FILE}`,
      () => new Promise<Response>((resolve) => (release = () => resolve(new Response('the log')))),
    )
    logged(service)
    const saved: { href: string; download: string }[] = []
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      saved.push({ href: this.href, download: this.download })
    })
    const m = open(service)
    const link = await until(() => m.find<HTMLAnchorElement>('.files a'))
    const click = new MouseEvent('click', { bubbles: true, cancelable: true })
    link.dispatchEvent(click)
    expect(click.defaultPrevented).toBe(true)
    // Held whole in the browser until it is saved: it says so meanwhile.
    await until(() => expect(m.find('.files [role="status"]').textContent).toBe('Downloading…'))
    release()
    await until(() => expect(saved.map((s) => s.download)).toEqual(['tetera-server.log']))
    expect(m.all('.files [role="status"]')).toHaveLength(0)
    expect(saved[0]?.href).toMatch(/^blob:/)
    const asked = service.server.requests(`GET ${FILE}`)
    expect(asked.map((r) => r.headers.get('Authorization'))).toEqual([`Bearer ${SECRET}`])
    expect(m.all('.files [role="alert"]')).toHaveLength(0)

    service.server.routes.set(`GET ${FILE}`, () =>
      Response.json({ detail: 'the log can’t be read' }, { status: 500 }),
    )
    link.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))
    await until(() =>
      expect(m.find('.files [role="alert"]').textContent).toContain(
        'The log file couldn’t be downloaded: the log can’t be read',
      ),
    )
  })
})
