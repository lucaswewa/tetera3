/**
 * The sign-in (P2.22, ADR-0033): the dialog that asks this browser for the token of a microscope
 * on the lab's network, and the button that signs out. `SignIn` is both, for one place of the
 * shell's; the client keeps the token, gives it on every call, and waits for it (`src/api/`).
 */
export { default as SignIn } from './SignIn.vue'
export { default as SignInDialog } from './SignInDialog.vue'
export { default as SignOut } from './SignOut.vue'
export {
  ASKED_SAID,
  REFUSED_SAID,
  SIGN_IN_TITLE,
  SIGN_OUT_LABEL,
  SIGN_OUT_QUESTION,
  SIGN_OUT_TITLE,
  TOKEN_HINT,
  TOKEN_LABEL,
  UNCHECKED_TITLE,
  uncheckedSaid,
  useSignIn,
  type Outcome,
} from './sign-in'
