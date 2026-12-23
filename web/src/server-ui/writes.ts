/**
 * Property writes not yet done (after microscope's `writes.ts`): the changes a field holds back
 * while its debounce runs, and the writes on their way. An action that reads the settings, as a
 * workflow's run does, waits for them first (`settled`), else the service may run it before a
 * change made a moment earlier, and use the setting from before.
 */

/** The writes on their way. */
const pending = new Set<Promise<unknown>>()

/** What sends each change held back now. */
const held = new Set<() => void>()

/** Keeps track of `write` until it's done, and returns it. */
export function track<T>(write: Promise<T>): Promise<T> {
  pending.add(write)
  const done = () => void pending.delete(write)
  write.then(done, done)
  return write
}

/** Registers `flush`, which sends a change held back now; the answer lets it go. */
export function holdBack(flush: () => void): () => void {
  held.add(flush)
  return () => void held.delete(flush)
}

/** Sends every change held back, then completes once every write, and any they lead to, is done. */
export async function settled(): Promise<void> {
  for (const flush of [...held]) flush()
  while (pending.size > 0) await Promise.allSettled([...pending])
}
