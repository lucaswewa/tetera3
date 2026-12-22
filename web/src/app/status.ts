// The status indicator's place (P1.11): the rail's foot, where the shell draws what is provided
// here. `install` provides P1.21's indicator, found at `src/features/status/StatusIndicator.vue`
// once that phase has added it, as `main.ts` finds the shell (ADR-0007), so that neither phase
// edits the other's files. A test provides its own, or none.
import type { Component, InjectionKey } from 'vue'

/** Where the app provides the status indicator: a component that takes no props. */
export const STATUS_INDICATOR: InjectionKey<Component | undefined> = Symbol('the status indicator')
