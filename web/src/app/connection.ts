// The connection's state, as the shell shows it (P1.11): connected, reconnecting or lost, the
// banner over the tab showing the last two. P1.10's client keeps the connection (ADR-0022), and
// its store gives the state the shell shows, `shown`, which `install` provides here.
import { inject, ref, type InjectionKey, type Ref } from 'vue'
import type { ShownState } from '../api'

/** Where the app provides the connection's state, for the shell to show. */
export const CONNECTION: InjectionKey<Readonly<Ref<ShownState>>> = Symbol('the connection')

/** The connection's state, as provided; connected where none is. */
export function useConnection(): Readonly<Ref<ShownState>> {
  return inject(CONNECTION, () => ref<ShownState>('connected'), true)
}
