/**
 * The Gallery's model (P1.27), after microscope's `web/src/gallery/GalleryPage.vue`, over the
 * `gallery` Thing (P1.19): the card types and bulk actions it offers; the page of datasets shown,
 * through the filter, read again as the store changes; the datasets selected; and deleting them,
 * one, the selected or all those shown, and the cards' own actions. What it couldn't do it says
 * in notices, which the reader dismisses.
 *
 * Since P4.09, a card's action is given the dataset where its input takes it, by its Thing's
 * description: a workflow's `run` in its settings (`cards.ts`, `actionInput`), and the Gallery
 * finds a dataset a path names, `#/gallery/<dataset>`, to view it.
 */
import {
  computed,
  onScopeDispose,
  ref,
  shallowRef,
  watch,
  type ComputedRef,
  type Ref,
  type ShallowRef,
} from 'vue'
import {
  ApiError,
  consume,
  messageOf,
  useConnectionStore,
  useThing,
  type TypedThing,
} from '../../api'
import type { Tone } from '../../ui/Notice.vue'
import {
  actionInput,
  keptLines,
  kindsOf,
  summaryOf,
  viewable,
  type BulkAction,
  type CardAction,
  type CardType,
  type Changed,
  type Deleted,
  type Entry,
  type Listed,
} from './cards'
import { choicesOf, type TypeChoice } from './filter'
import { pageCount } from './pages'
import { useGalleryPreferences } from './preferences'
import { Rereader } from './reread'

/** Something the Gallery tells: what it couldn't do, or what a deletion kept. */
export interface GalleryNotice {
  readonly id: number
  readonly tone: Tone
  readonly title: string
  readonly lines: readonly string[]
}

/** The Gallery's state, and what can be done in it. */
export interface Gallery {
  /** Whether the service has a gallery: undefined until its Things are known. */
  readonly available: ComputedRef<boolean | undefined>
  /** The card types, once read. */
  readonly cardTypes: Readonly<ShallowRef<readonly CardType[] | undefined>>
  /** The filter's choices: one for each title the card types have. */
  readonly choices: ComputedRef<readonly TypeChoice[]>
  /** The card types the filter shows. */
  readonly shownTypes: ComputedRef<readonly CardType[]>
  /** What the selection offers. */
  readonly bulkActions: Readonly<ShallowRef<readonly BulkAction[]>>
  /** The page shown, from 1. */
  readonly page: Ref<number>
  /** The page's datasets, once read. */
  readonly listed: Readonly<ShallowRef<Listed | undefined>>
  /** How many pages there are. */
  readonly pages: ComputedRef<number>
  /** Whether a page is being read. */
  readonly reading: Readonly<Ref<boolean>>
  /** Why the page couldn't be read, if it couldn't. */
  readonly failure: Readonly<Ref<string | undefined>>
  /** Whether the filter hides every card type. */
  readonly nothingShown: ComputedRef<boolean>
  /** The datasets selected, by ID, on any page. */
  readonly selected: Readonly<Ref<ReadonlySet<string>>>
  /** Whether a deletion, or an action, is under way. */
  readonly working: Readonly<Ref<boolean>>
  /** What the Gallery tells, the newest last. */
  readonly notices: Readonly<Ref<readonly GalleryNotice[]>>
  /** Reads the page again, now: and what the gallery offers, if that couldn't be read. */
  refresh(): Promise<void>
  /** Selects dataset `id`, or unselects it. */
  select(id: string, selected: boolean): void
  /** Selects every dataset on the page. */
  selectPage(): void
  /** Unselects every dataset. */
  clearSelection(): void
  /** Deletes the dataset of `entry`. */
  remove(entry: Entry): Promise<void>
  /** Runs `action` on the datasets selected. */
  runBulk(action: BulkAction): Promise<void>
  /** Deletes every dataset of the card types shown. */
  deleteAll(): Promise<void>
  /**
   * Runs one of `entry`'s card's actions, the dataset where the action's input takes it, and
   * says so as it runs and once it has.
   */
  runAction(entry: Entry, action: CardAction): Promise<void>
  /**
   * Dataset `id`'s entry, to view, from the page shown or its details: undefined, and told, if it
   * can't be had or has nothing to view; undefined too if `signal` gives up first.
   */
  toView(id: string, signal?: AbortSignal): Promise<Entry | undefined>
  /** Sends notice `id` away. */
  dismiss(id: number): void
}

/** The Gallery, while the calling component lasts. */
export function useGallery(): Gallery {
  const connection = useConnectionStore()
  const gallery = useThing('gallery')
  const preferences = useGalleryPreferences()

  const cardTypes = shallowRef<readonly CardType[]>()
  const bulkActions = shallowRef<readonly BulkAction[]>([])
  const listed = shallowRef<Listed>()
  const page = ref(1)
  const reading = ref(false)
  const failure = ref<string>()
  const selected = shallowRef<ReadonlySet<string>>(new Set())
  const working = ref(false)
  const notices = shallowRef<readonly GalleryNotice[]>([])
  const stopped = new AbortController()
  const rereader = new Rereader(read)
  onScopeDispose(() => {
    stopped.abort()
    rereader.dispose()
  })

  const available = computed(() =>
    connection.descriptions === undefined ? undefined : gallery.value !== undefined,
  )
  const choices = computed(() => choicesOf(cardTypes.value ?? [], preferences.hidden))
  const shownTypes = computed(() => {
    const shown = new Set(choices.value.flatMap((choice) => (choice.shown ? choice.names : [])))
    return (cardTypes.value ?? []).filter((type) => shown.has(type.name))
  })
  const nothingShown = computed(
    () => (cardTypes.value?.length ?? 0) > 0 && shownTypes.value.length === 0,
  )
  /** The filter as `list_data` takes it: none for every type, as when none is hidden. */
  const filter = computed(() =>
    shownTypes.value.length === (cardTypes.value?.length ?? 0)
      ? []
      : shownTypes.value.map((type) => type.name),
  )
  const filterKey = computed(() => filter.value.join('\n'))
  const shownKinds = computed(() => kindsOf(shownTypes.value))
  const pages = computed(() => pageCount(listed.value?.total ?? 0, preferences.perPage))

  let told = 0
  /** Tells `title` and `lines`: the notice's ID, to send it away by. */
  function notify(tone: Tone, title: string, lines: readonly string[] = []): number {
    told += 1
    notices.value = [...notices.value, { id: told, tone, title, lines }]
    return told
  }

  function dismiss(id: number): void {
    notices.value = notices.value.filter((notice) => notice.id !== id)
  }

  /** Each read is numbered: only the newest is shown. */
  let reads = 0

  async function read(): Promise<void> {
    rereader.cancel()
    const thing = gallery.value
    if (thing === undefined || cardTypes.value === undefined) return
    const mine = (reads += 1)
    if (nothingShown.value) {
      listed.value = { entries: [], total: 0, offset: 0 }
      failure.value = undefined
      reading.value = false
      return
    }
    reading.value = true
    const limit = preferences.perPage
    try {
      const got = await thing.run(
        'list_data',
        { card_types: filter.value, offset: (page.value - 1) * limit, limit },
        { signal: stopped.signal },
      )
      if (mine !== reads) return
      const last = pageCount(got.total, limit)
      if (page.value > last) {
        // The page is past the last, as after a deletion: the last is shown instead.
        page.value = last
        return
      }
      listed.value = got
      failure.value = undefined
    } catch (error) {
      if (mine === reads && !stopped.signal.aborted) failure.value = messageOf(error)
    } finally {
      if (mine === reads) reading.value = false
    }
  }

  /** Reads what the gallery offers, then the page: as it is first shown, and as its stream opens. */
  async function start(thing: TypedThing<'gallery'>): Promise<void> {
    try {
      const [types, actions] = await Promise.all([
        thing.read('card_types', { signal: stopped.signal }),
        thing.read('bulk_actions', { signal: stopped.signal }),
      ])
      cardTypes.value = types
      bulkActions.value = actions
    } catch (error) {
      if (!stopped.signal.aborted) failure.value = messageOf(error)
      return
    }
    await read()
  }

  function refresh(): Promise<void> {
    const thing = gallery.value
    if (thing === undefined) return Promise.resolve()
    return cardTypes.value === undefined ? start(thing) : read()
  }

  function changed(change: Changed): void {
    if (change.what === 'deleted' && change.dataset != null) unselect([change.dataset])
    // A change to a dataset of a kind the filter doesn't show can't change the page.
    if (change.kind != null && !shownKinds.value.has(change.kind)) return
    rereader.changed()
  }

  watch(
    gallery,
    (thing, _, onCleanup) => {
      if (thing === undefined) return
      void start(thing)
      onCleanup(thing.subscribe('changed', changed, { onOpen: () => void start(thing) }))
    },
    { immediate: true },
  )
  watch(page, () => void read())
  watch([filterKey, () => preferences.perPage], () => {
    if (page.value === 1) void read()
    else page.value = 1
  })

  function select(id: string, on: boolean): void {
    const now = new Set(selected.value)
    if (on) now.add(id)
    else now.delete(id)
    selected.value = now
  }

  function unselect(ids: readonly string[]): void {
    if (!ids.some((id) => selected.value.has(id))) return
    const now = new Set(selected.value)
    for (const id of ids) now.delete(id)
    selected.value = now
  }

  function selectPage(): void {
    const now = new Set(selected.value)
    for (const entry of listed.value?.entries ?? []) now.add(entry.card.dataset)
    selected.value = now
  }

  function clearSelection(): void {
    selected.value = new Set()
  }

  /** Runs `work`, one at a time, and then reads the page again. */
  async function doing(work: () => Promise<void>): Promise<void> {
    if (working.value) return
    working.value = true
    try {
      await work()
    } finally {
      working.value = false
    }
    await read()
  }

  /** What a deletion kept, told; the datasets it deleted, unselected. */
  function deleted(output: Deleted): void {
    unselect(output.deleted)
    const lines = keptLines(output, listed.value?.entries ?? [])
    if (lines.length === 1) notify('warning', 'A dataset was kept', lines)
    else if (lines.length > 1) notify('warning', `${lines.length} datasets were kept`, lines)
  }

  /** Thing `name`, used without its types: a card type's or a bulk action's, named as data. */
  function other(name: string) {
    const td = connection.descriptions?.[name]
    return td === undefined ? undefined : consume(connection.client, name, td)
  }

  function remove(entry: Entry): Promise<void> {
    const { name, dataset } = entry.card
    return doing(async () => {
      try {
        await connection.client.request(new URL(entry.links.delete, connection.client.root), {
          method: 'DELETE',
        })
        unselect([dataset])
      } catch (error) {
        if (error instanceof ApiError && error.status === 409) {
          notify('warning', `${name} is being written`, ['It can be deleted once it is finished.'])
        } else notify('danger', `${name} wasn’t deleted`, [messageOf(error)])
      }
    })
  }

  function runBulk(action: BulkAction): Promise<void> {
    const datasets = [...selected.value]
    if (datasets.length === 0) return Promise.resolve()
    return doing(async () => {
      const thing = other(action.thing)
      if (thing === undefined) {
        notify('danger', `${action.label} isn’t offered`, [`The service has no ${action.thing}.`])
        return
      }
      try {
        const output = await thing.run(action.action, { datasets })
        if (isDeleted(output)) deleted(output)
        else unselect(datasets)
      } catch (error) {
        notify('danger', `${action.label} failed`, [messageOf(error)])
      }
    })
  }

  function deleteAll(): Promise<void> {
    const names = shownTypes.value.map((type) => type.name)
    const thing = gallery.value
    if (names.length === 0 || thing === undefined) return Promise.resolve()
    return doing(async () => {
      try {
        deleted(await thing.run('delete_all_data', { card_types: names }))
      } catch (error) {
        notify('danger', 'The datasets weren’t deleted', [messageOf(error)])
      }
    })
  }

  function runAction(entry: Entry, action: CardAction): Promise<void> {
    const { name, dataset } = entry.card
    return doing(async () => {
      const thing = other(action.thing)
      if (thing === undefined) {
        notify('danger', `${action.label} isn’t offered`, [`The service has no ${action.thing}.`])
        return
      }
      // The dataset goes where the action's input takes it (P4.09).
      const input = actionInput(thing.td.actions?.[action.action]?.input, dataset)
      // A workflow's run lasts as long as its job, which leaving the tab doesn't cancel: the
      // reader is told it runs meanwhile.
      const running = notify('info', `${action.label}: running`, [`For ${name}.`])
      try {
        const summary = summaryOf(await thing.run(action.action, input))
        notify('success', `${action.label}: done`, [`For ${name}.`, ...(summary ? [summary] : [])])
      } catch (error) {
        const line = `For ${name}: ${messageOf(error)}`
        if (error instanceof ApiError && error.kind === 'busy') {
          notify('warning', 'The microscope is busy', [line])
        } else notify('danger', `${action.label} failed`, [line])
      } finally {
        dismiss(running)
      }
    })
  }

  /**
   * Dataset `id`'s entry, to view, as a path names it (`#/gallery/<dataset>`): from the page
   * shown, or by its details. Undefined if the service has no gallery, or `signal` gives up
   * first; what else kept it is told.
   */
  async function toView(id: string, signal?: AbortSignal): Promise<Entry | undefined> {
    const found = await find(id, signal)
    if (found === undefined || viewable(found)) return found
    const { name, viewer } = found.card
    notify('info', `${name} has nothing to view`, [
      viewer.type === 'none' ? 'Its card type has no viewer.' : 'It has no frame yet.',
    ])
    return undefined
  }

  /** Dataset `id`'s entry, from the page shown or its details, as `toView` says. */
  async function find(id: string, signal?: AbortSignal): Promise<Entry | undefined> {
    const shown = listed.value?.entries.find((one) => one.card.dataset === id)
    if (shown !== undefined) return shown
    const gone = () => signal?.aborted === true || stopped.signal.aborted
    const thing = await known(signal)
    if (thing === undefined || gone()) return undefined
    try {
      const { entry } = await thing.run('details', { dataset: id }, { signal })
      return entry
    } catch (error) {
      if (!gone()) notify('danger', 'The dataset can’t be viewed', [messageOf(error)])
      return undefined
    }
  }

  /** The gallery's Thing, once the service's Things are known: undefined if it has none. */
  function known(signal?: AbortSignal): Promise<TypedThing<'gallery'> | undefined> {
    return new Promise((resolve) => {
      const watching: { stop?: () => void } = {}
      let ended = false
      const end = (thing: TypedThing<'gallery'> | undefined) => {
        if (ended) return
        ended = true
        signal?.removeEventListener('abort', given)
        // Called as the watch starts, it has no stop yet: it stops just after.
        queueMicrotask(() => watching.stop?.())
        resolve(thing)
      }
      const given = () => end(undefined)
      signal?.addEventListener('abort', given, { once: true })
      if (signal?.aborted === true) return end(undefined)
      watching.stop = watch(
        [gallery, () => connection.descriptions],
        ([thing, descriptions]) => {
          if (thing !== undefined || descriptions !== undefined) end(thing)
        },
        { immediate: true },
      )
    })
  }

  return {
    available,
    cardTypes,
    choices,
    shownTypes,
    bulkActions,
    page,
    listed,
    pages,
    reading,
    failure,
    nothingShown,
    selected,
    working,
    notices,
    refresh,
    select,
    selectPage,
    clearSelection,
    remove,
    runBulk,
    deleteAll,
    runAction,
    toView,
    dismiss,
  }
}

/** Whether an action's output says what deleting did, as `delete_data`'s does. */
function isDeleted(output: unknown): output is Deleted {
  if (typeof output !== 'object' || output === null) return false
  const { deleted, kept } = output as Record<string, unknown>
  return Array.isArray(deleted) && Array.isArray(kept)
}
