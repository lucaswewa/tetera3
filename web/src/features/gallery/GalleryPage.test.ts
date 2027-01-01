// The Gallery tab (P1.27), after microscope's test of its Gallery page: the datasets a page at a
// time, the newest first, under the tab's heading; their cards, thumbnails only or with their
// details; the filter by card type, a title offered once, and the cards a page holds, kept for the
// next visit; the page read again as the store changes; the selection, and deleting what it holds,
// one dataset, or all of the types shown, each asked first; a card's actions; the keys; what can't
// be done, said; and the viewer opened from a card. Since P4.09, a card's action given its dataset
// where the action's input takes it, a workflow's run in its settings, said as it runs, what its
// job did once done, and a busy microscope said as Control says it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { FIRST_RETRY } from '../../api'
import { problem } from '../../api/testing'
import { press, until } from '../../ui/testing'
import Gallery from '../../views/Gallery.vue'
import { PREFERENCES_KEY } from './preferences'
import { REREAD_EVERY } from './reread'
import {
  CARD_TYPES,
  GalleryService,
  RUN_INPUT,
  datasetId,
  entry,
  mountGallery,
  type MountedGallery,
} from './testing'

const mounted: MountedGallery[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: GalleryService): MountedGallery {
  const m = mountGallery(service, Gallery)
  mounted.push(m)
  return m
}

/** `count` captures, the newest first, numbered from `count` down. */
const captures = (count: number) => Array.from({ length: count }, (_, i) => entry(count - i))

const names = (m: MountedGallery) => m.all('article.card h2').map((h) => h.textContent)
const card = (m: MountedGallery, name: string) => {
  const found = m.all('article.card').find((c) => c.querySelector('h2')?.textContent === name)
  if (found === undefined) throw new Error(`no card for ${name}`)
  return found
}
/** The button whose text, or name, is `label`. */
const button = (m: MountedGallery, label: string, within: ParentNode = document.body) => {
  const found = [...within.querySelectorAll<HTMLButtonElement>('button')].find(
    (b) => b.getAttribute('aria-label') === label || b.textContent?.trim() === label,
  )
  if (found === undefined) throw new Error(`no button ${label}`)
  return found
}
const has = (label: string, within: ParentNode = document.body) =>
  [...within.querySelectorAll('button')].some(
    (b) => b.getAttribute('aria-label') === label || b.textContent?.trim() === label,
  )
const said = (m: MountedGallery) => m.find('.showing').textContent
const dialog = () => document.querySelector<HTMLElement>('.ui-dialog')
const kept = () => JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? 'null') as unknown
const typeBox = (m: MountedGallery, title: string) => {
  const label = m.all('.sidebar label.type').find((l) => l.textContent?.trim() === title)
  const box = label?.querySelector('input')
  if (box == null) throw new Error(`no box for ${title}`)
  return box
}
const tick = (box: HTMLInputElement, on: boolean) => {
  box.checked = on
  box.dispatchEvent(new Event('change'))
}
const reads = (service: GalleryService) => service.inputs('list_data').length
/** Vue's and the fake service's work done, on the fake clock, for what should stay as it is. */
async function settled() {
  await vi.advanceTimersByTimeAsync(0)
  await nextTick()
  await vi.advanceTimersByTimeAsync(0)
}

describe('the Gallery tab', () => {
  it('lists the newest datasets a page at a time, under its heading', async () => {
    const service = new GalleryService(captures(20))
    const m = open(service)
    const heading = m.find('h1')
    expect(heading.textContent).toBe('Gallery')
    expect(m.find('section.gallery').getAttribute('aria-labelledby')).toBe(heading.id)
    await until(() => expect(names(m)).toHaveLength(18))
    expect(names(m).slice(0, 2)).toEqual(['Capture 20', 'Capture 19'])
    expect(said(m)).toBe('Showing 1–18 of 20')
    expect(service.inputs('list_data').at(-1)).toEqual({ card_types: [], offset: 0, limit: 18 })
    const current = m.find('nav.pages [aria-current="page"]')
    expect(current.textContent?.trim()).toBe('1')
    button(m, 'The next page').click()
    await until(() => expect(names(m)).toEqual(['Capture 2', 'Capture 1']))
    expect(said(m)).toBe('Showing 19–20 of 20')
    expect(service.inputs('list_data').at(-1)).toEqual({ card_types: [], offset: 18, limit: 18 })
    expect(button(m, 'The next page').disabled).toBe(true)
    button(m, 'Page 1').click()
    await until(() => expect(names(m)).toHaveLength(18))
  })

  it('shows each card’s thumbnail, name, type, state, fields and downloads', async () => {
    const service = new GalleryService([
      entry(2, {
        state: 'writing',
        frames: 3,
        planned: 10,
        messages: [{ level: 'info', text: 'Being written: 3 of 10 frames so far.' }],
        downloads: [{ label: 'Everything (ZIP)' }, { label: 'Metadata', secondary: true }],
      }),
      entry(1, { thumbnail: false }),
    ])
    const m = open(service)
    await until(() => expect(names(m)).toEqual(['Capture 2', 'Capture 1']))
    const one = card(m, 'Capture 2')
    const at = `http://tetera.test/api/v1/captures/${datasetId(2)}`
    expect(one.querySelector('img')?.getAttribute('src')).toBe(`${at}/thumbnail`)
    expect(one.querySelector('.picture')?.getAttribute('aria-label')).toBe('View Capture 2')
    expect(one.querySelector('.type')?.textContent?.trim()).toBe('Capture')
    expect(one.querySelector('.messages')?.textContent?.trim()).toBe(
      'Being written: 3 of 10 frames so far.',
    )
    const fields = [...one.querySelectorAll('.field')].map((f) => [
      f.querySelector('dt')?.textContent,
      f.querySelector('dd')?.textContent?.trim(),
    ])
    expect(fields[0]).toEqual(['Size', '64 × 48 px'])
    expect(fields[1]?.[0]).toBe('Taken')
    expect(one.querySelector('dd time')?.getAttribute('datetime')).toBe('2026-12-22T10:02:00Z')
    const zip = one.querySelector<HTMLAnchorElement>('.foot > a')
    expect([
      zip?.textContent?.trim(),
      zip?.getAttribute('href'),
      zip?.hasAttribute('download'),
    ]).toEqual(['Everything (ZIP)', `${at}/zip`, true])
    const more = one.querySelector('details.more')
    expect(more?.querySelector('summary')?.textContent).toBe('More downloads')
    expect(more?.querySelector('a')?.getAttribute('href')).toBe(`${at}/metadata`)
    expect(has('Delete Capture 2', one)).toBe(true)
    // With no thumbnail, its type's symbol stands in its place.
    const other = card(m, 'Capture 1')
    expect(other.querySelector('img')).toBeNull()
    expect(other.querySelector('.picture svg')).not.toBeNull()
  })

  it('shows its type’s symbol where a thumbnail fails to load', async () => {
    const m = open(new GalleryService(captures(1)))
    await until(() => expect(names(m)).toEqual(['Capture 1']))
    const picture = card(m, 'Capture 1').querySelector('.picture')
    picture?.querySelector('img')?.dispatchEvent(new Event('error'))
    await until(() => expect(picture?.querySelector('img')).toBeNull())
    expect(picture?.querySelector('svg')).not.toBeNull()
  })

  it('shows the thumbnails only, and the details again, kept for the next visit', async () => {
    const service = new GalleryService(captures(2))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(2))
    button(m, 'Show thumbnails only').click()
    await until(() => expect(m.all('article.card dl')).toHaveLength(0))
    expect(m.all('article.card .taken time')).toHaveLength(2)
    expect(m.find('ul.grid').classList.contains('small')).toBe(true)
    expect(kept()).toMatchObject({ thumbnailsOnly: true })
    press(document.body, 't')
    await until(() => expect(m.all('article.card dl')).toHaveLength(2))
    expect(has('Show thumbnails only')).toBe(true)
  })

  it('filters the cards by type, and holds as many to a page as asked, kept', async () => {
    const service = new GalleryService([
      entry(3, { kind: 'burst', name: 'Burst 3' }),
      entry(2),
      entry(1, { kind: 'scan', name: 'Scan 1' }),
    ])
    const m = open(service)
    await until(() => expect(names(m)).toEqual(['Burst 3', 'Capture 2', 'Scan 1']))
    const titles = m.all('.sidebar label.type').map((l) => l.textContent?.trim())
    expect(titles).toEqual(CARD_TYPES.map((type) => type.title))
    tick(typeBox(m, 'Capture'), false)
    await until(() => expect(names(m)).toEqual(['Burst 3', 'Scan 1']))
    expect(service.inputs('list_data').at(-1)).toEqual({
      card_types: ['burst', 'stack', 'scan', 'sequence', 'result'],
      offset: 0,
      limit: 18,
    })
    expect(kept()).toMatchObject({ hidden: ['capture'] })
    for (const type of CARD_TYPES) tick(typeBox(m, type.title), false)
    await until(() => expect(names(m)).toEqual([]))
    expect(m.find('.empty').textContent).toContain('No card type is shown.')
    // Then nothing is asked for.
    const before = reads(service)
    tick(typeBox(m, 'Scan'), true)
    await until(() => expect(names(m)).toEqual(['Scan 1']))
    expect(reads(service)).toBe(before + 1)
  })

  it('offers a title once, and shows or hides every card type of it', async () => {
    // As `capture` shows its own captures and bursts with card types of its own (P1.24).
    const own = (name: string, kind: string) => {
      const standard = CARD_TYPES.find((type) => type.name === kind)
      if (standard === undefined) throw new Error(`no card type ${kind}`)
      return { ...standard, name, workflow: 'capture' }
    }
    const service = new GalleryService([
      entry(3, { cardType: 'tetera.capture', name: 'Capture 3' }),
      entry(2),
      entry(1, { kind: 'scan', name: 'Scan 1' }),
    ])
    service.cardTypes = [
      ...CARD_TYPES,
      own('tetera.burst', 'burst'),
      own('tetera.capture', 'capture'),
    ]
    const m = open(service)
    await until(() => expect(names(m)).toEqual(['Capture 3', 'Capture 2', 'Scan 1']))
    const titles = m.all('.sidebar label.type').map((l) => l.textContent?.trim())
    expect(titles).toEqual(CARD_TYPES.map((type) => type.title))
    tick(typeBox(m, 'Capture'), false)
    await until(() => expect(names(m)).toEqual(['Scan 1']))
    expect(service.inputs('list_data').at(-1)).toMatchObject({
      card_types: ['burst', 'stack', 'scan', 'sequence', 'result', 'tetera.burst'],
    })
    expect(kept()).toMatchObject({ hidden: ['capture', 'tetera.capture'] })
    button(m, 'Delete all…').click()
    await until(() => expect(dialog()).not.toBeNull())
    const listed = [...(dialog()?.querySelectorAll('.asked li') ?? [])].map((li) => li.textContent)
    expect(listed).toEqual(['Burst', 'Z-stack', 'Scan', 'Sequence', 'Result'])
    button(m, 'Cancel', dialog() as HTMLElement).click()
    await until(() => expect(dialog()).toBeNull())
    tick(typeBox(m, 'Capture'), true)
    await until(() => expect(names(m)).toEqual(['Capture 3', 'Capture 2', 'Scan 1']))
    expect(kept()).toMatchObject({ hidden: [] })
  })

  it('holds 25 cards to a page if asked, from the first page', async () => {
    const service = new GalleryService(captures(30))
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ perPage: 25 }))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(25))
    expect(said(m)).toBe('Showing 1–25 of 30')
    button(m, 'The next page').click()
    await until(() => expect(names(m)).toHaveLength(5))
  })

  it('reads the page again as the store changes, once for a burst, skipping kinds not shown', async () => {
    const service = new GalleryService(captures(2))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(2))
    await until(() => expect(service.followed).toBe(true))
    await settled()
    const before = reads(service)
    service.datasets.unshift(entry(3))
    for (const what of ['created', 'updated', 'finished'] as const) {
      service.send({ what, project: 'p', dataset: datasetId(3), kind: 'capture' })
    }
    await vi.advanceTimersByTimeAsync(REREAD_EVERY)
    await until(() => expect(names(m)).toEqual(['Capture 3', 'Capture 2', 'Capture 1']))
    expect(reads(service)).toBe(before + 1)
    // A change to a kind the filter doesn't show isn't read.
    tick(typeBox(m, 'Burst'), false)
    await until(() => expect(reads(service)).toBe(before + 2))
    service.send({ what: 'created', project: 'p', dataset: datasetId(9), kind: 'burst' })
    await vi.advanceTimersByTimeAsync(2 * REREAD_EVERY)
    await settled()
    expect(reads(service)).toBe(before + 2)
  })

  it('shows the newest page read, whatever order the answers come in', async () => {
    const service = new GalleryService(captures(20))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(18))
    await settled()
    // A read of the first page, slow to come back; then the second page, at once.
    const release = service.hold('list_data')
    button(m, 'Read the gallery again').click()
    await settled()
    button(m, 'The next page').click()
    await until(() => expect(names(m)).toEqual(['Capture 2', 'Capture 1']))
    release()
    await settled()
    await settled()
    expect(names(m)).toEqual(['Capture 2', 'Capture 1'])
    expect(said(m)).toBe('Showing 19–20 of 20')
  })

  it('unselects a dataset the store says is deleted', async () => {
    const service = new GalleryService(captures(2))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(2))
    await until(() => expect(service.followed).toBe(true))
    const box = card(m, 'Capture 2').querySelector('input') as HTMLInputElement
    tick(box, true)
    await until(() => expect(m.find('.bar .count').textContent).toBe('1 selected'))
    service.datasets.shift()
    service.send({ what: 'deleted', project: 'p', dataset: datasetId(2), kind: 'capture' })
    await until(() => expect(m.all('.bar .count')).toHaveLength(0))
    await vi.advanceTimersByTimeAsync(REREAD_EVERY)
    await until(() => expect(names(m)).toEqual(['Capture 1']))
  })

  it('reads the page again when its stream of events opens again', async () => {
    const service = new GalleryService(captures(1))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(1))
    await until(() => expect(service.followed).toBe(true))
    await settled()
    const before = reads(service)
    service.datasets.unshift(entry(2))
    service.streams.at(-1)?.fail()
    await vi.advanceTimersByTimeAsync(FIRST_RETRY)
    await until(() => expect(names(m)).toEqual(['Capture 2', 'Capture 1']))
    expect(reads(service)).toBeGreaterThan(before)
  })

  it('reads it again on its key and its button, and goes through the pages by key', async () => {
    const service = new GalleryService(captures(40))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(18))
    await settled()
    let before = reads(service)
    press(document.body, 'r')
    await until(() => expect(reads(service)).toBe(before + 1))
    before = reads(service)
    button(m, 'Read the gallery again').click()
    await until(() => expect(reads(service)).toBe(before + 1))
    press(document.body, ']')
    await until(() => expect(said(m)).toBe('Showing 19–36 of 40'))
    press(document.body, ']')
    await until(() => expect(said(m)).toBe('Showing 37–40 of 40'))
    press(document.body, ']')
    press(document.body, '[')
    await until(() => expect(said(m)).toBe('Showing 19–36 of 40'))
  })

  it('selects datasets on any page, and deletes them once asked, saying what was kept', async () => {
    const service = new GalleryService(captures(20))
    service.busy.add(datasetId(19))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(18))
    const box = (name: string) =>
      card(m, name).querySelector<HTMLInputElement>('input[type="checkbox"]') as HTMLInputElement
    expect(box('Capture 20').getAttribute('aria-label')).toBe('Select Capture 20')
    tick(box('Capture 20'), true)
    tick(box('Capture 19'), true)
    await until(() => expect(m.find('.bar .count').textContent).toBe('2 selected'))
    expect(card(m, 'Capture 20').classList.contains('chosen')).toBe(true)
    button(m, 'The next page').click()
    await until(() => expect(names(m)).toEqual(['Capture 2', 'Capture 1']))
    tick(box('Capture 1'), true)
    await until(() => expect(m.find('.bar .count').textContent).toBe('3 selected'))

    button(m, 'Delete').click()
    await until(() => expect(dialog()).not.toBeNull())
    expect(dialog()?.textContent).toContain('Delete 3 datasets')
    expect(dialog()?.textContent).toContain('Delete the datasets selected? They can’t be got back.')
    button(m, 'Cancel', dialog() as HTMLElement).click()
    await until(() => expect(dialog()).toBeNull())
    expect(service.inputs('delete_data')).toEqual([])

    button(m, 'Delete').click()
    await until(() => expect(dialog()).not.toBeNull())
    button(m, 'Delete', dialog() as HTMLElement).click()
    await until(() => expect(service.inputs('delete_data')).toHaveLength(1))
    expect(service.inputs('delete_data')[0]).toEqual({
      datasets: [datasetId(20), datasetId(19), datasetId(1)],
    })
    await until(() => expect(m.find('.notices').textContent).toContain('A dataset was kept'))
    // The kept dataset is named where the page shows it, and stays selected.
    expect(m.find('.notices').textContent).toContain('A dataset is being written.')
    await until(() => expect(m.find('.bar .count').textContent).toBe('1 selected'))
    // The page past the last now shows the last.
    await until(() => expect(said(m)).toBe('Showing 1–18 of 18'))
    button(m, 'Dismiss: A dataset was kept').click()
    await until(() => expect(m.all('.notices')).toHaveLength(0))
    button(m, 'Clear the selection').click()
    await until(() => expect(has('Select this page')).toBe(true))
    button(m, 'Select this page').click()
    await until(() => expect(m.find('.bar .count').textContent).toBe('18 selected'))
  })

  it('deletes one dataset once asked, and says when it is being written', async () => {
    const service = new GalleryService(captures(2))
    service.busy.add(datasetId(1))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(2))
    button(m, 'Delete Capture 2').click()
    await until(() => expect(dialog()?.textContent).toContain('Delete Capture 2'))
    expect(dialog()?.textContent).toContain('Delete this dataset? It can’t be got back.')
    button(m, 'Delete', dialog() as HTMLElement).click()
    await until(() => expect(names(m)).toEqual(['Capture 1']))
    expect(service.server.requests(`DELETE /api/v1/captures/${datasetId(2)}`)).toHaveLength(1)
    // The focus was on what has gone: it is given to the tab's heading.
    await until(() => expect(document.activeElement).toBe(m.find('h1')))

    button(m, 'Delete Capture 1').click()
    await until(() => expect(dialog()).not.toBeNull())
    button(m, 'Delete', dialog() as HTMLElement).click()
    await until(() =>
      expect(m.find('.notices').textContent).toContain('Capture 1 is being written'),
    )
    expect(m.find('.notices').textContent).toContain('It can be deleted once it is finished.')
    expect(m.find('.notices [role="alert"]')).not.toBeNull()
    expect(names(m)).toEqual(['Capture 1'])
  })

  it('deletes every dataset of the types shown once asked', async () => {
    const service = new GalleryService([entry(2, { kind: 'scan', name: 'Scan 2' }), entry(1)])
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(2))
    tick(typeBox(m, 'Scan'), false)
    await until(() => expect(names(m)).toEqual(['Capture 1']))
    button(m, 'Delete all…').click()
    await until(() => expect(dialog()).not.toBeNull())
    expect(dialog()?.textContent).toContain('Delete every dataset of the types shown, 1 in all?')
    const listed = [...(dialog()?.querySelectorAll('.asked li') ?? [])].map((li) => li.textContent)
    expect(listed).toEqual(['Capture', 'Burst', 'Z-stack', 'Sequence', 'Result'])
    button(m, 'Delete all', dialog() as HTMLElement).click()
    await until(() => expect(service.inputs('delete_all_data')).toHaveLength(1))
    expect(service.inputs('delete_all_data')[0]).toEqual({
      card_types: ['capture', 'burst', 'stack', 'sequence', 'result'],
    })
    await until(() => expect(names(m)).toEqual([]))
    expect(m.find('.empty').textContent).toContain('No dataset of the types shown is here.')
    tick(typeBox(m, 'Scan'), true)
    await until(() => expect(names(m)).toEqual(['Scan 2']))
  })

  it('runs a card’s actions, asking first where its type says to', async () => {
    const service = new GalleryService([
      entry(1, {
        actions: [
          { label: 'Look again', thing: 'gallery', action: 'details', secondary: false },
          {
            label: 'Stitch',
            thing: 'stitcher',
            action: 'stitch',
            confirm: 'Stitch this scan?',
            secondary: true,
          },
        ],
      }),
    ])
    const m = open(service)
    await until(() => expect(names(m)).toEqual(['Capture 1']))
    button(m, 'Look again').click()
    await until(() => expect(service.inputs('details')).toEqual([{ dataset: datasetId(1) }]))
    await until(() => expect(m.find('.notices').textContent).toContain('Look again: done'))
    button(m, 'Stitch').click()
    await until(() => expect(dialog()?.textContent).toContain('Stitch this scan?'))
    expect(dialog()?.textContent).toContain('Capture 1')
    button(m, 'Stitch', dialog() as HTMLElement).click()
    await until(() => expect(m.find('.notices').textContent).toContain('Stitch isn’t offered'))
    expect(m.find('.notices').textContent).toContain('The service has no stitcher.')
  })

  it('gives a workflow’s run its dataset in its settings, says it runs, and what it did', async () => {
    const stitchAgain = { label: 'Stitch again', thing: 'stitch', action: 'run', secondary: false }
    const service = new GalleryService([
      entry(1, { kind: 'scan', name: 'Scan 1', actions: [stitchAgain] }),
    ])
    // P4.04's stitch, as a workflow: its run's input is RunInput, and its output the job.
    service.addThing('stitch', {
      run: {
        input: RUN_INPUT,
        answer: () => ({
          id: '0193f000-0000-7000-8000-00000000abcd',
          state: 'completed',
          result: {
            datasets: [datasetId(2)],
            artifacts: [],
            summary: 'stitched 6 images into 700 × 500 px',
            output: null,
          },
        }),
      },
    })
    const release = service.hold('run')
    const m = open(service)
    await until(() => expect(names(m)).toEqual(['Scan 1']))
    button(m, 'Stitch again').click()
    await until(() => expect(m.find('.notices').textContent).toContain('Stitch again: running'))
    expect(m.find('.notices .notice').classList.contains('info')).toBe(true)
    expect(m.find('.notices').textContent).toContain('For Scan 1.')
    expect(service.inputsOf('stitch', 'run')).toEqual([{ settings: { dataset: datasetId(1) } }])
    release()
    await until(() => expect(m.find('.notices').textContent).toContain('Stitch again: done'))
    // Running no more: the notice that said so is gone.
    const notices = m.all('.notices .notice')
    expect(notices).toHaveLength(1)
    expect(notices[0]?.classList.contains('success')).toBe(true)
    expect([...(notices[0]?.querySelectorAll('.text p') ?? [])].map((p) => p.textContent)).toEqual([
      'For Scan 1.',
      'Stitched 6 images into 700 × 500 px.',
    ])
  })

  it('says the microscope is busy as Control does, and any other refusal as a failure', async () => {
    const stitchAgain = { label: 'Stitch again', thing: 'stitch', action: 'run', secondary: false }
    const service = new GalleryService([
      entry(1, { kind: 'scan', name: 'Scan 1', actions: [stitchAgain] }),
    ])
    let refusal = problem(409, 'GlobalLockBusyError', 'a scan has the stage')
    service.addThing('stitch', { run: { input: RUN_INPUT, answer: () => refusal } })
    const m = open(service)
    await until(() => expect(names(m)).toEqual(['Scan 1']))
    button(m, 'Stitch again').click()
    await until(() => expect(m.find('.notices').textContent).toContain('The microscope is busy'))
    const busy = m.find('.notices .notice')
    expect(busy.classList.contains('warning')).toBe(true)
    expect(busy.querySelector('.text')?.textContent).toBe('For Scan 1: a scan has the stage')
    expect(m.all('.notices .notice')).toHaveLength(1)
    button(m, 'Dismiss: The microscope is busy', busy).click()
    await until(() => expect(m.all('.notices .notice')).toHaveLength(0))

    refusal = problem(400, 'Bad Request', 'the scan has no images')
    button(m, 'Stitch again').click()
    await until(() => expect(m.find('.notices').textContent).toContain('Stitch again failed'))
    const failed = m.find('.notices .notice')
    expect(failed.classList.contains('danger')).toBe(true)
    expect(failed.querySelector('.text')?.textContent).toBe('For Scan 1: the scan has no images')
  })

  it('says when the page can’t be read, and reads it again when asked', async () => {
    const service = new GalleryService(captures(1))
    service.failing.set('list_data', 'the store is closed')
    const m = open(service)
    await until(() =>
      expect(m.find('.cards').textContent).toContain('The gallery couldn’t be read'),
    )
    expect(m.find('.cards').textContent).toContain('the store is closed')
    service.failing.delete('list_data')
    button(m, 'Try again').click()
    await until(() => expect(names(m)).toEqual(['Capture 1']))
    expect(m.find('.cards').textContent).not.toContain('couldn’t be read')
  })

  it('says when the gallery is empty', async () => {
    const m = open(new GalleryService([]))
    await until(() => expect(m.find('.empty').textContent).toContain('Nothing is here yet'))
    expect(said(m)).toBe('')
    expect(button(m, 'Delete all…').disabled).toBe(true)
    expect(has('Select this page')).toBe(false)
  })

  it('hides the sidebar, and shows it again, kept', async () => {
    const m = open(new GalleryService(captures(1)))
    await until(() => expect(names(m)).toHaveLength(1))
    const toggle = button(m, 'Hide the sidebar')
    expect(toggle.getAttribute('aria-expanded')).toBe('true')
    expect(toggle.getAttribute('aria-controls')).toBe(m.find('.sidebar').id)
    toggle.click()
    await until(() => expect(m.find('.sidebar').style.display).toBe('none'))
    expect(kept()).toMatchObject({ sidebar: false })
    expect(button(m, 'Show the sidebar').getAttribute('aria-expanded')).toBe('false')
  })

  it('opens the viewer from a card, over the tab, and gives the focus back as it closes', async () => {
    const service = new GalleryService(captures(1))
    const m = open(service)
    await until(() => expect(names(m)).toHaveLength(1))
    const picture = button(m, 'View Capture 1')
    picture.focus()
    picture.click()
    await until(() => expect(m.find('.viewer')).toBeDefined())
    const viewer = m.find('.viewer')
    expect(viewer.getAttribute('role')).toBe('dialog')
    expect(m.find(`#${viewer.getAttribute('aria-labelledby') ?? ''}`).textContent).toBe('Capture 1')
    expect(m.find('.content').hasAttribute('inert')).toBe(true)
    await until(() => expect(document.activeElement).toBe(viewer))
    // The tab's keys are the viewer's while it is open.
    const before = reads(service)
    press(viewer, 'r')
    await settled()
    expect(reads(service)).toBe(before)
    press(viewer, 'Escape')
    await until(() => expect(m.all('.viewer')).toHaveLength(0))
    expect(m.find('.content').hasAttribute('inert')).toBe(false)
    await until(() => expect(document.activeElement).toBe(picture))
    await nextTick()
  })
})
