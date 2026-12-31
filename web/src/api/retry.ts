/**
 * The waits before what broke is followed again (ADR-0022): a stream of events or of frames, a
 * Thing's socket, and a binary stream, each alike. The client's module gives them too.
 */

/** The first wait before what broke is followed again, ms: each is twice the last. */
export const FIRST_RETRY = 250

/** The longest wait before what broke is followed again, ms. */
export const LONGEST_RETRY = 5_000

/** How long what is followed must stay open for the next wait to be the first again, ms. */
export const STEADY = 5_000
