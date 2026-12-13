<script lang="ts">
  // Shown over the hidden workspace from the moment the user locks or closes (#306)
  // until the page reloads or the app quits.
  import Icon from "$lib/Icon.svelte";
  import { closing } from "$lib/closing.svelte";
</script>

<main class="closing" data-hush="closing">
  <Icon name="lock" size={28} />
  <h2>{closing.title}</h2>
  <p class="muted" role="status" aria-live="polite">{closing.text}</p>
</main>

<style>
  .closing {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    background: var(--bg);
    color: var(--text);
  }

  h2 {
    margin: 0;
    font-size: var(--fs-lg);
  }

  p {
    margin: 0;
    min-height: 1.4em;
    color: var(--muted);
    font-size: var(--fs-md);
  }
</style>
