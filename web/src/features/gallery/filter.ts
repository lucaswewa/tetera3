/**
 * The Gallery's filter (P1.27): one choice for each title the card types have, in the order the
 * service lists them. A workflow may show its own datasets of a kind with a card type of its own,
 * titled as the kind's standard one is, as `capture` shows its captures and bursts (P1.24). A
 * choice shows or hides every card type of its title, so a title is offered once, and hiding it
 * hides every card labelled with it.
 */
import type { CardType } from './cards'

/** One of the filter's choices: a title, with the card types that have it. */
export interface TypeChoice {
  /** The title its card types share, as their cards show it. */
  readonly title: string
  /** The symbol of the first of them. */
  readonly icon: string
  /** Their names, in the order the service lists them. */
  readonly names: readonly string[]
  /** Whether their datasets are shown: unless one of them is hidden. */
  readonly shown: boolean
}

/**
 * The filter's choices among `types`, those `hidden` names hidden. A choice one of whose types is
 * hidden is hidden whole, so a type registered after its title was hidden is hidden too.
 */
export function choicesOf(types: readonly CardType[], hidden: readonly string[]): TypeChoice[] {
  const titles = new Map<string, { icon: string; names: string[] }>()
  for (const type of types) {
    const choice = titles.get(type.title)
    if (choice === undefined) titles.set(type.title, { icon: type.icon, names: [type.name] })
    else choice.names.push(type.name)
  }
  return [...titles].map(([title, { icon, names }]) => ({
    title,
    icon,
    names,
    shown: !names.some((name) => hidden.includes(name)),
  }))
}
