/**
 * The sign-in (P2.22, ADR-0033): the token a microscope on the lab's network asks every caller
 * for, asked of this browser in a dialog while the service wants it and none is kept, checked by
 * the client's `signIn`, and kept in the browser; and signing out, which forgets it here. On
 * loopback, where the service asks for no token, none of it shows.
 *
 * Its words follow the app's: the microscope, in plain short sentences.
 */
import { computed, onScopeDispose, readonly, shallowRef } from 'vue'
import { ApiError, useClient, type Asked, type Client, type SignedIn } from '../../api'

/** The dialog's title. */
export const SIGN_IN_TITLE = 'Sign in to the microscope'

/** Why the dialog asks for the token, as its description says it. */
export const ASKED_SAID: Readonly<Record<Asked, string>> = {
  missing: 'The microscope is on the lab’s network, and asks this browser for its token.',
  refused: 'The microscope refused the token this browser kept. It may have a new one.',
  'signed-out': 'This browser signed out of the microscope. Give its token to sign in again.',
}

/** The token's field: its label. */
export const TOKEN_LABEL = 'Token'

/** Where an administrator finds the token (ADR-0033), as the field's hint says it. */
export const TOKEN_HINT =
  'An administrator finds it on the microscope’s computer, in network\\token.txt in its data ' +
  'folder: C:\\ProgramData\\Tetera, unless it was moved.'

/** What the field says of a token the microscope refused. */
export const REFUSED_SAID = 'The microscope refused that token. Check it, and try again.'

/** The notice of a token the microscope couldn't check: its title. */
export const UNCHECKED_TITLE = 'The microscope couldn’t check the token'

/** The sign-out's button: its name, which its tooltip shows. */
export const SIGN_OUT_LABEL = 'Sign out of the microscope'

/** The sign-out's question: its title, and what it says. */
export const SIGN_OUT_TITLE = 'Sign out of the microscope?'
export const SIGN_OUT_QUESTION =
  'This browser forgets the microscope’s token, and asks for it again before anything else.'

/** What came of the last token given, said while the dialog asks again. */
export type Outcome =
  /** The microscope refused it. */
  | { readonly kind: 'refused' }
  /** The microscope couldn't say: no answer, or its own fault. */
  | { readonly kind: 'unchecked'; readonly error: ApiError }

/** What the notice of a token the microscope couldn't check says of `error`. */
export function uncheckedSaid(error: ApiError): string {
  return error.status === undefined
    ? 'It didn’t answer. Try again once it does.'
    : `It said: ${error.message}`
}

/**
 * The sign-in of `client`'s service: whether and why the token is asked for, whether the browser
 * is signed in, the token being checked, what came of the last one, and the acts.
 */
export function useSignIn(client: Client = useClient()) {
  const token = client.token
  const checking = shallowRef(false)
  const outcome = shallowRef<Outcome | undefined>(undefined)
  let controller: AbortController | undefined

  /**
   * Gives `typed` to the microscope, as the dialog's field holds it: kept if it takes it, and said
   * if it refuses it or can't check it. Nothing while another is being checked.
   */
  async function signIn(typed: string): Promise<SignedIn | undefined> {
    if (checking.value) return undefined
    checking.value = true
    outcome.value = undefined
    const own = (controller = new AbortController())
    try {
      const signed = await client.signIn(typed, { signal: own.signal })
      if (signed === 'refused') outcome.value = { kind: 'refused' }
      return signed
    } catch (e) {
      // Given up as the page left: nothing to say.
      if (own.signal.aborted) return undefined
      const error = e instanceof ApiError ? e : new ApiError('network', String(e), { cause: e })
      outcome.value = { kind: 'unchecked', error }
      return undefined
    } finally {
      if (controller === own) controller = undefined
      checking.value = false
    }
  }

  onScopeDispose(() => controller?.abort())

  return {
    /** Why the token is asked for: none while it isn't. */
    asked: token.asked,
    /** Whether the dialog shows: while the token is asked for. */
    shown: computed(() => token.asked.value !== undefined),
    /** Whether the browser is signed in: the service wants a token, and one is kept. */
    signedIn: computed(() => token.wanted.value && token.kept.value),
    /** Whether a token given is being checked. */
    checking: readonly(checking),
    /** What came of the last token given, until the next is given. */
    outcome: readonly(outcome),
    signIn,
    /** Signs the browser out: the token is forgotten, and asked for again. */
    signOut: () => token.forget(),
  }
}
