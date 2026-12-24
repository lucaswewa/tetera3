// The log read for the Logging tab (P1.21), after Tetera's `web/src/features/logging/LoggingTab.vue`:
// P1.18's `logs` Thing, its newest records read with `search`, then followed by its `record`
// event, at the least level chosen. The first page is asked for at once, beside the tail, and what
// the tail brings meanwhile is taken when it comes; once the tail's stream opens, what came between
// the page and the tail is asked for. The opening isn't waited for: a proxy may hold a stream's
// answer until the stream first sends, as Vite's dev server did before P1.10 flushed it, and
// teta-wot's first keep-alive is 15 s on. A record heard after a gap in the numbers has the gap
// filled by `search`, after the last accounted for; so does one the ring holds that the tail
// hasn't brought a second later, as teta-wot drops a subscriber's messages in a burst; so do those
// the tail missed while its stream was down. A server that began a new run, its numbers from 1
// again, is read again from its start. Older records are read a page at a time, going back, as
// they are wanted. The ring and the log's files are read every 5 s.
import { computed, onScopeDispose, ref, shallowRef, watch, type Ref } from 'vue'
import { messageOf, useConnectionStore, useThing } from '../../api'
import { LogBook, PAGE, atLeast, leavesGap, type Entry, type Level, type LogFile } from './log'

/** How often the ring and the log's files are read, ms. */
export const RING_EVERY = 5_000

/** How long the tail has to bring a record the ring holds before it is asked for, ms. */
export const LATE = 1_000

/** The log as the tab reads it. */
export interface LogReader {
  /** The records kept, which `version` counts each change of. */
  readonly book: LogBook
  readonly version: Readonly<Ref<number>>
  /** Whether the log is being read from its newest. */
  readonly reading: Readonly<Ref<boolean>>
  /** Why it couldn't be, if it couldn't. */
  readonly unread: Readonly<Ref<string | undefined>>
  /** Whether older records match that aren't read yet. */
  readonly older: Readonly<Ref<boolean>>
  /** Whether they are being read, and why they couldn't be, if they couldn't. */
  readonly readingOlder: Readonly<Ref<boolean>>
  readonly olderUnread: Readonly<Ref<string | undefined>>
  /** Whether the log holds no record at any level; undefined until the ring is read. */
  readonly empty: Readonly<Ref<boolean | undefined>>
  /** The log's files, to download; undefined until they are read. */
  readonly files: Readonly<Ref<readonly LogFile[] | undefined>>
  /** Whether the service has the log at all. */
  readonly offered: Readonly<Ref<boolean>>
  /** Reads the log again from its newest, and follows its tail again if it had ended. */
  again(): void
  /** Reads the page of older records before the oldest kept, if there are more. */
  readOlder(): Promise<void>
}

/** The log at `level` and above, read and followed while the calling scope lasts. */
export function useLogReader(level: Readonly<Ref<Level>>): LogReader {
  const connection = useConnectionStore()
  const logs = useThing('logs')
  const system = useThing('system')
  const book = new LogBook()
  const version = ref(0)
  const reading = ref(false)
  const unread = ref<string>()
  const older = ref(false)
  const readingOlder = ref(false)
  const olderUnread = ref<string>()
  const files = shallowRef<readonly LogFile[]>()
  /** How many records the ring held when last read. */
  const held = ref<number>()
  /** Whether the tail brought any record, at any level, since the log was read. */
  const heardAny = ref(false)
  /** Bumped to follow the tail again once its stream has ended. */
  const following = ref(0)

  /** Each reading of the log from its newest: an answer to an older one is dropped. */
  let generation = 0
  /** The last record accounted for: kept, or known not to be wanted. Undefined until read. */
  let through: number | undefined
  /** What the tail brought while the first page, or a check after its stream opened, was asked. */
  let early: Entry[] | undefined
  /** When the server's run began, as the log was read. */
  let started: string | undefined
  /** Whether a gap is being filled, and whether another was found meanwhile. */
  let filling = false
  let fillAgain = false
  /** Whether the tail's stream opened while the first page was asked for: what came between the
   * page and the tail is asked for once it is read. */
  let missed = false
  let ringTimer: ReturnType<typeof setTimeout> | undefined
  let lateTimer: ReturnType<typeof setTimeout> | undefined
  let gone = false

  const changed = () => (version.value += 1)
  function add(entries: readonly Entry[]): void {
    if (book.add(entries) > 0) changed()
  }

  /** When the server's run began, if it says. */
  async function startedNow(): Promise<string | undefined> {
    const found = system.value
    if (found === undefined) return undefined
    try {
      return await found.read('started')
    } catch {
      return undefined
    }
  }

  async function readFiles(): Promise<void> {
    const thing = logs.value
    if (thing === undefined) return
    try {
      files.value = await thing.read('files')
    } catch {
      // The files listed last stay, until a read works.
    }
  }

  /** Reads the log from its newest, as the level asks, then takes what the tail brought. */
  async function begin(): Promise<void> {
    const thing = logs.value
    if (thing === undefined || gone) return
    const mine = ++generation
    book.clear()
    through = undefined
    early = []
    missed = false
    filling = false
    fillAgain = false
    older.value = false
    olderUnread.value = undefined
    heardAny.value = false
    reading.value = true
    unread.value = undefined
    clearTimeout(lateTimer)
    changed()
    try {
      const [page, ring, start] = await Promise.all([
        thing.run('search', { level: level.value, limit: PAGE }),
        // The ring says only whether the log is empty: the page is read without it.
        thing.read('ring').catch(() => undefined),
        startedNow(),
      ])
      if (mine !== generation) return
      started = start
      if (ring !== undefined) held.value = ring.held
      add(page.entries)
      older.value = page.more
      through = page.last_seq
      const waiting = early ?? []
      early = undefined
      for (const one of waiting) hear(one)
      if (missed) void fill()
    } catch (error) {
      if (mine !== generation) return
      early = undefined
      unread.value = messageOf(error)
    } finally {
      if (mine === generation) reading.value = false
    }
    void readFiles()
  }

  /** A record the tail brought: kept if the level asks for it; a gap before it filled. */
  function hear(entry: Entry): void {
    if (early !== undefined) {
      early.push(entry)
      return
    }
    if (through === undefined) return
    heardAny.value = true
    const gap = leavesGap(through, entry.seq)
    if (atLeast(entry.level, level.value)) add([entry])
    if (gap) void fill()
    else through = Math.max(through, entry.seq)
  }

  /** Fills the gap after the last record accounted for, a page at a time, to the tail. */
  async function fill(): Promise<void> {
    const thing = logs.value
    if (thing === undefined || through === undefined) return
    if (filling) {
      fillAgain = true
      return
    }
    filling = true
    const mine = generation
    try {
      do {
        fillAgain = false
        let more = true
        while (more) {
          const after: number | undefined = through
          if (after === undefined) return
          const page = await thing.run('search', { level: level.value, after, limit: PAGE })
          if (mine !== generation) return
          // Its numbers behind those accounted for: a new run, read from its start.
          if (page.last_seq < after) {
            void begin()
            return
          }
          add(page.entries)
          more = page.more
          const last = page.entries.at(-1)?.seq ?? after
          through = Math.max(through ?? after, more ? last : Math.max(last, page.last_seq))
        }
      } while (fillAgain)
    } catch {
      // The next record heard, or the ring, finds the gap again.
    } finally {
      if (mine === generation) filling = false
    }
  }

  /** The tail's stream opened, or its Thing was described anew: read the log, or what it
   * missed, and whether the server began a new run meanwhile. */
  function opened(): void {
    if (reading.value) {
      missed = true
      return
    }
    if (through === undefined) {
      void begin()
      return
    }
    void reopened()
  }

  async function reopened(): Promise<void> {
    const mine = generation
    early = []
    const now = await startedNow()
    if (mine !== generation) return
    const waiting = early ?? []
    early = undefined
    if (now !== undefined && started !== undefined && now !== started) {
      void begin()
      return
    }
    for (const one of waiting) hear(one)
    void fill()
    void readFiles()
  }

  /** Reads the ring and the files: a record the ring holds that the tail hasn't brought in a
   * second is asked for, and numbers behind those accounted for mean a new run. */
  async function tick(): Promise<void> {
    const thing = logs.value
    const before = through
    if (thing !== undefined && connection.state === 'connected' && !reading.value) {
      const mine = generation
      try {
        const [ring] = await Promise.all([thing.read('ring'), readFiles()])
        if (mine === generation) {
          held.value = ring.held
          if (before !== undefined && ring.last_seq < before) void begin()
          else if (before !== undefined && ring.last_seq > before) {
            const newest = ring.last_seq
            clearTimeout(lateTimer)
            lateTimer = setTimeout(() => {
              if (mine === generation && through !== undefined && newest > through) void fill()
            }, LATE)
          }
        }
      } catch {
        // Read again at the next tick.
      }
    }
    schedule()
  }

  function schedule(): void {
    clearTimeout(ringTimer)
    if (!gone) ringTimer = setTimeout(() => void tick(), RING_EVERY)
  }

  /** Reads older records, a page before the oldest kept. */
  async function readOlder(): Promise<void> {
    const thing = logs.value
    const first = book.first
    if (thing === undefined || first === undefined || !older.value || book.full) return
    if (readingOlder.value) return
    const mine = generation
    readingOlder.value = true
    olderUnread.value = undefined
    try {
      const page = await thing.run('search', { level: level.value, before: first, limit: PAGE })
      if (mine !== generation) return
      add(page.entries)
      older.value = page.more
    } catch (error) {
      if (mine === generation) olderUnread.value = messageOf(error)
    } finally {
      if (mine === generation) readingOlder.value = false
    }
  }

  // The tail, followed while the Thing is described, and the log read beside it at once. A
  // description read again, after contact was made again, follows the tail anew and reads what
  // it missed, or the log from its start if the server began a new run; so does the tail's
  // stream opening again.
  watch(
    [logs, following],
    ([thing], _, onCleanup) => {
      if (thing === undefined) return
      const leave = thing.subscribe('record', hear, {
        onOpen: opened,
        onEnd: (error) => {
          generation += 1
          reading.value = false
          unread.value = `its records can’t be followed: ${messageOf(error)}`
        },
      })
      onCleanup(leave)
      opened()
    },
    { immediate: true },
  )

  // Another level: the log read again for it.
  watch(level, () => void begin())

  schedule()
  onScopeDispose(() => {
    gone = true
    generation += 1
    clearTimeout(ringTimer)
    clearTimeout(lateTimer)
  })

  const empty = computed(() => {
    void version.value
    if (held.value === undefined) return undefined
    return held.value === 0 && book.size === 0 && !heardAny.value
  })

  return {
    book,
    version,
    reading,
    unread,
    older,
    readingOlder,
    olderUnread,
    empty,
    files,
    offered: computed(() => logs.value !== undefined),
    again: () => {
      // Followed anew, and read from the newest as it is.
      through = undefined
      following.value += 1
    },
    readOlder,
  }
}
