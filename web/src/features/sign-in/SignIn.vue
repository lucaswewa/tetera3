<script setup lang="ts">
// The sign-in (P2.22, ADR-0033), in one place of the shell's: the button that signs out, drawn
// where it is put, while the browser is signed in to a microscope that asks for its token; and
// the dialog that asks for the token, over the page wherever it is put. On loopback, where the
// microscope asks for no token, neither shows.
import SignInDialog from './SignInDialog.vue'
import SignOut from './SignOut.vue'
</script>

<template>
  <SignOut />
  <SignInDialog />
</template>
