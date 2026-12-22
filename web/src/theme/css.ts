// The stylesheet's reader (ADR-0007): the rules of tokens.css read from its text, the custom
// properties that reach the root by the cascade, and a colour token worked out as a browser
// works it out, so the contrast of a pair can be measured as WCAG 2.2 defines it.
//
// It knows what the tokens use and refuses the rest, saying what, rather than guess: hex
// colours, `rgb()`, `transparent`, `var()` (CSS Variables), and `light-dark()` and
// `color-mix(in srgb, …)` (CSS Color 5).

/** A colour scheme, as `light-dark()` picks by it. */
export type Scheme = 'light' | 'dark'

/** A rule: its selectors, its declarations in order, and the `@media` condition it is under. */
export interface Rule {
  readonly selectors: readonly string[]
  readonly declarations: ReadonlyMap<string, string>
  readonly media: string | undefined
}

/** A colour in sRGB: each channel from 0 to 1, and its alpha. */
export interface Colour {
  readonly r: number
  readonly g: number
  readonly b: number
  readonly alpha: number
}

/** The root's attributes, such as `data-accent` and `data-theme`. */
export type Attributes = Readonly<Record<string, string>>

/** The rules of `css`, its comments taken out; a rule inside `@media` carries its condition. */
export function readRules(css: string): Rule[] {
  const rules: Rule[] = []
  readBlock(css.replace(/\/\*[\s\S]*?\*\//g, ''), undefined, rules)
  return rules
}

function readBlock(text: string, media: string | undefined, into: Rule[]): void {
  let at = 0
  for (;;) {
    const open = text.indexOf('{', at)
    if (open < 0) {
      const rest = text.slice(at).trim()
      if (rest !== '') throw new Error(`\`${rest}\` is outside any rule`)
      return
    }
    const prelude = text.slice(at, open).trim()
    const close = closing(text, open)
    const body = text.slice(open + 1, close)
    if (prelude.startsWith('@media')) readBlock(body, prelude.slice('@media'.length).trim(), into)
    else if (prelude.startsWith('@')) throw new Error(`\`${prelude}\` isn't read`)
    else {
      const selectors = splitTop(prelude, ',').map((s) => s.trim())
      into.push({ selectors, declarations: readDeclarations(body), media })
    }
    at = close + 1
  }
}

/** Where the brace at `open` is closed. */
function closing(text: string, open: number): number {
  let depth = 0
  for (let i = open; i < text.length; i++) {
    if (text[i] === '{') depth++
    else if (text[i] === '}' && --depth === 0) return i
  }
  throw new Error('a `{` is never closed')
}

/** `text` split at each `by` outside brackets. */
function splitTop(text: string, by: string): string[] {
  const parts: string[] = []
  let depth = 0
  let from = 0
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    if (c === '(' || c === '[') depth++
    else if (c === ')' || c === ']') depth--
    else if (c === by && depth === 0) {
      parts.push(text.slice(from, i))
      from = i + 1
    }
  }
  parts.push(text.slice(from))
  return parts
}

function readDeclarations(body: string): Map<string, string> {
  const out = new Map<string, string>()
  for (const part of splitTop(body, ';')) {
    if (part.trim() === '') continue
    const colon = part.indexOf(':')
    if (colon < 0) throw new Error(`\`${part.trim()}\` isn't a declaration`)
    const name = part.slice(0, colon).trim()
    const value = part
      .slice(colon + 1)
      .trim()
      .replace(/\s+/g, ' ')
    out.set(name.startsWith('--') ? name : name.toLowerCase(), value)
  }
  return out
}

/**
 * The declarations that reach the root with `attributes`, by the cascade: of the rules whose
 * selectors match it, the most specific last, and of equals the later. A rule under `@media`
 * applies only when `media` says its condition holds.
 */
export function rootDeclarations(
  rules: readonly Rule[],
  attributes: Attributes = {},
  media: (condition: string) => boolean = () => false,
): Map<string, string> {
  const applying = rules
    .map((rule, order) => ({
      rule,
      order,
      specificity: Math.max(-1, ...rule.selectors.map((s) => rootSpecificity(s, attributes))),
    }))
    .filter(({ rule, specificity }) => specificity >= 0 && (!rule.media || media(rule.media)))
    .sort((a, b) => a.specificity - b.specificity || a.order - b.order)
  const out = new Map<string, string>()
  for (const { rule } of applying)
    for (const [name, value] of rule.declarations) out.set(name, value)
  return out
}

/** The custom properties that reach the root, as `rootDeclarations` finds them: the tokens. */
export function rootTokens(
  rules: readonly Rule[],
  attributes: Attributes = {},
  media: (condition: string) => boolean = () => false,
): Map<string, string> {
  const all = rootDeclarations(rules, attributes, media)
  return new Map([...all].filter(([name]) => name.startsWith('--')))
}

/**
 * How specific `selector` is, if it matches the root with `attributes`; -1 if it doesn't. It
 * knows `:root`, `html` and attribute selectors, alone or compounded: anything else is taken
 * not to match.
 */
export function rootSpecificity(selector: string, attributes: Attributes): number {
  let rest = selector.trim()
  let specificity = 0
  while (rest !== '') {
    let m: RegExpExecArray | null
    if ((m = /^:root/.exec(rest))) specificity += 10
    else if ((m = /^html/.exec(rest))) specificity += 1
    else if ((m = /^\[([\w-]+)(?:=(['"]?)([^'"\]]*)\2)?\]/.exec(rest))) {
      const has = attributes[m[1] ?? '']
      if (has === undefined || (m[3] !== undefined && has !== m[3])) return -1
      specificity += 10
    } else return -1
    rest = rest.slice(m[0].length)
  }
  return specificity
}

/** A value read: a word, or a function with its arguments, each a list of values. */
type Node = string | { readonly fn: string; readonly args: Node[][] }

/** `value` read into words and functions. */
function parse(value: string): Node[] {
  const tokens = value.match(/[^\s(),/]+\(?|[(),/]/g) ?? []
  let at = 0
  const args = (inside: boolean): Node[][] => {
    const out: Node[][] = [[]]
    while (at < tokens.length) {
      const token = tokens[at++] ?? ''
      const last = out[out.length - 1] ?? []
      if (token === ')') {
        if (!inside) throw new Error(`\`${value}\` closes what it never opened`)
        return out
      }
      if (token === ',') out.push([])
      else if (token === '(') throw new Error(`\`${value}\` has a bracket without a function`)
      else if (token.endsWith('('))
        last.push({ fn: token.slice(0, -1).toLowerCase(), args: args(true) })
      else last.push(token)
    }
    if (inside) throw new Error(`\`${value}\` leaves a function open`)
    return out
  }
  const top = args(false)
  if (top.length !== 1) throw new Error(`\`${value}\` is a list, not one value`)
  return top[0] ?? []
}

/** Whether `name` holds a colour: a hex colour, `transparent`, a colour function, or a token
 * that does. What it holds is not worked out: `resolveColour` does that. */
export function isColour(name: string, tokens: ReadonlyMap<string, string>): boolean {
  const value = tokens.get(name)
  if (value === undefined || splitTop(value, ',').length > 1) return false
  const nodes = parse(value)
  const [node] = nodes
  if (nodes.length !== 1 || node === undefined) return false
  if (typeof node === 'string') return node.startsWith('#') || node === 'transparent'
  if (node.fn === 'var') return isColour(String(node.args[0]?.[0] ?? ''), tokens)
  return ['light-dark', 'color-mix', 'rgb', 'rgba'].includes(node.fn)
}

/** `value` as a colour in `scheme`, its `var()`s from `tokens`. Throws, saying why, when it
 * can't be worked out. */
export function resolveColour(
  value: string,
  tokens: ReadonlyMap<string, string>,
  scheme: Scheme,
): Colour {
  return colourOf(parse(value), { tokens, scheme, seen: [] })
}

interface Context {
  readonly tokens: ReadonlyMap<string, string>
  readonly scheme: Scheme
  readonly seen: readonly string[]
}

function colourOf(nodes: Node[], context: Context): Colour {
  const [node] = nodes
  if (nodes.length !== 1 || node === undefined) {
    throw new Error(`\`${nodes.map(show).join(' ')}\` isn't one colour`)
  }
  if (typeof node === 'string') return word(node)
  switch (node.fn) {
    case 'var':
      return variable(node.args, context)
    case 'light-dark':
      if (node.args.length !== 2) throw new Error('`light-dark()` takes two colours')
      return colourOf(node.args[context.scheme === 'light' ? 0 : 1] ?? [], context)
    case 'color-mix':
      return mix(node.args, context)
    case 'rgb':
    case 'rgba':
      return rgb(node.args)
    default:
      throw new Error(`\`${node.fn}()\` isn't read`)
  }
}

function show(node: Node): string {
  return typeof node === 'string' ? node : `${node.fn}(…)`
}

function variable(args: Node[][], context: Context): Colour {
  const [name, extra] = [args[0] ?? [], args.length > 2]
  const key = name.length === 1 && typeof name[0] === 'string' ? name[0] : ''
  if (!key.startsWith('--') || extra) throw new Error('`var()` takes a name and a fallback')
  if (context.seen.includes(key)) throw new Error(`\`${key}\` refers to itself`)
  const value = context.tokens.get(key)
  if (value === undefined) {
    if (args[1] === undefined) throw new Error(`\`${key}\` isn't defined`)
    return colourOf(args[1], context)
  }
  return colourOf(parse(value), { ...context, seen: [...context.seen, key] })
}

function word(text: string): Colour {
  if (text === 'transparent') return { r: 0, g: 0, b: 0, alpha: 0 }
  const hex = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(text)?.[1]
  if (hex === undefined) throw new Error(`\`${text}\` isn't a colour the reader knows`)
  const full = hex.length <= 4 ? [...hex].map((c) => c + c).join('') : hex
  const byte = (i: number) => parseInt(full.slice(i * 2, i * 2 + 2), 16) / 255
  return { r: byte(0), g: byte(1), b: byte(2), alpha: full.length === 8 ? byte(3) : 1 }
}

/** `rgb()`, as `rgb(r g b)`, `rgb(r g b / a)`, `rgb(r, g, b)` or `rgba(r, g, b, a)`. */
function rgb(args: Node[][]): Colour {
  const flat = args.length === 1 ? (args[0] ?? []) : args.map((a) => (a.length === 1 ? a[0] : ''))
  const words = flat.filter((n): n is string => typeof n === 'string' && n !== '/')
  if (
    words.length !== flat.filter((n) => n !== '/').length ||
    words.length < 3 ||
    words.length > 4
  ) {
    throw new Error('`rgb()` takes three numbers, and an alpha')
  }
  const channel = (w: string) => clamp(w.endsWith('%') ? number(w) / 100 : number(w) / 255)
  const alpha =
    words[3] === undefined ? 1 : clamp(number(words[3]) / (words[3].endsWith('%') ? 100 : 1))
  return {
    r: channel(words[0] ?? ''),
    g: channel(words[1] ?? ''),
    b: channel(words[2] ?? ''),
    alpha,
  }
}

function number(word: string): number {
  const n = Number(word.replace(/%$/, ''))
  if (word === '' || Number.isNaN(n)) throw new Error(`\`${word}\` isn't a number`)
  return n
}

function clamp(n: number): number {
  return Math.min(1, Math.max(0, n))
}

/**
 * `color-mix(in srgb, A p%, B q%)`, as CSS Color 5 says: a weight left out is the rest of
 * 100; weights that don't come to 100 are scaled to it, and if they came to less, the alpha is
 * scaled by what they came to. Mixed premultiplied by alpha, channel by channel.
 */
function mix(args: Node[][], context: Context): Colour {
  const space = (args[0] ?? []).join(' ')
  if (space !== 'in srgb') throw new Error(`\`color-mix(${space}, …)\` isn't read: only in srgb`)
  if (args.length !== 3) throw new Error('`color-mix()` takes a space and two colours')
  const a = part(args[1] ?? [], context)
  const b = part(args[2] ?? [], context)
  let p: number
  let q: number
  if (a.weight === undefined && b.weight === undefined) [p, q] = [50, 50]
  else if (a.weight === undefined) [p, q] = [100 - (b.weight ?? 0), b.weight ?? 0]
  else if (b.weight === undefined) [p, q] = [a.weight, 100 - a.weight]
  else [p, q] = [a.weight, b.weight]
  const sum = p + q
  if (sum <= 0) throw new Error('`color-mix()` weighs nothing')
  const [wa, wb] = [p / sum, q / sum]
  const alpha = a.colour.alpha * wa + b.colour.alpha * wb
  const channel = (x: number, y: number) =>
    alpha === 0 ? 0 : (x * a.colour.alpha * wa + y * b.colour.alpha * wb) / alpha
  return {
    r: channel(a.colour.r, b.colour.r),
    g: channel(a.colour.g, b.colour.g),
    b: channel(a.colour.b, b.colour.b),
    alpha: alpha * (Math.min(sum, 100) / 100),
  }
}

function part(arg: Node[], context: Context): { colour: Colour; weight: number | undefined } {
  const weights = arg.filter((n): n is string => typeof n === 'string' && n.endsWith('%'))
  if (weights.length > 1) throw new Error('a colour in `color-mix()` has one weight')
  const weight = weights[0] === undefined ? undefined : number(weights[0])
  if (weight !== undefined && (weight < 0 || weight > 100)) {
    throw new Error(`\`${weight}%\` is outside 0% to 100%`)
  }
  const colour = colourOf(
    arg.filter((n) => !(typeof n === 'string' && n.endsWith('%'))),
    context,
  )
  return { colour, weight }
}

/** WCAG 2.2's relative luminance, each channel made linear by sRGB's transfer function
 * (IEC 61966-2-1). */
export function luminance(c: Colour): number {
  const linear = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
  return 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

/** WCAG 2.2's contrast ratio, from 1 to 21. A colour with alpha has none of its own: refused. */
export function contrast(a: Colour, b: Colour): number {
  if (a.alpha < 1 || b.alpha < 1) throw new Error('a colour with alpha has no contrast of its own')
  const [la, lb] = [luminance(a), luminance(b)]
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05)
}
