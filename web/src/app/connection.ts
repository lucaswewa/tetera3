// The connection's state, as the shell shows it (P1.11): connected, reconnecting or lost, the
// banner over the tab showing the last two. P1.10's client keeps the connection (ADR-0022) and
// is to give its state here once both have merged: until then `install` provides `unwired`, which
// nothing changes but the end-to-end tests, and which stays connected.
import { inject, ref, type InjectionKey, type Ref } from 'vue'

/** The states, as the shell knows them. */
export const CONNECTION_STATES = ['connected', 'reconnecting', 'lost'] as const

/** The connection's state: answered, trying again after a failure, or failing. */
export type ConnectionState = (typeof CONNECTION_STATES)[number]

/** Where the app provides the connection's state, for the shell to show. */
export const CONNECTION: InjectionKey<Readonly<Ref<ConnectionState>>> = Symbol('the connection')

/** The state `install` provides until P1.10's client is wired in its place. */
export const unwired = ref<ConnectionState>('connected')

/** The connection's state, as provided; connected where none is. */
export function useConnection(): Readonly<Ref<ConnectionState>> {
  return inject(CONNECTION, () => ref<ConnectionState>('connected'), true)
}
