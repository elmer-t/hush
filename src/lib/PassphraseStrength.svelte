<script lang="ts">
  // Strength meter, warning and guidance under a new passphrase (create vault, change
  // passphrase). Advisory only: Hush accepts any passphrase that is not empty (#249).
  import { PASSPHRASE_GUIDANCE, passphraseStrength } from "$lib/passphrase";
  import Icon from "$lib/Icon.svelte";

  // `question`: what the form asks before it uses a very weak passphrase (#249). It
  // takes the place of the warning, next to the level.
  let { passphrase, id, question = null }: { passphrase: string; id?: string; question?: string | null } = $props();

  const LABELS = { empty: "", weak: "Weak", fair: "Fair", strong: "Strong" };
  const FILLED = { empty: 0, weak: 1, fair: 2, strong: 3 };

  const strength = $derived(passphraseStrength(passphrase));
</script>

<div class="strength" {id} data-level={strength.level}>
  {#if strength.level !== "empty"}
    <div class="meter" aria-hidden="true">
      {#each [1, 2, 3] as n (n)}
        <span class:on={n <= FILLED[strength.level]}></span>
      {/each}
    </div>
  {/if}
  <p class="status" aria-live="polite">
    {#if strength.level !== "empty"}
      <span class="label">{LABELS[strength.level]}</span>
      {#if question}
        <span class="warning question" role="alert"><Icon name="warning" size={13} strokeWidth={2} />{question}</span>
      {:else if strength.warning}
        <span class="warning"><Icon name="warning" size={13} strokeWidth={2} />{strength.warning}</span>
      {/if}
    {/if}
  </p>
  <p class="guidance">{PASSPHRASE_GUIDANCE}</p>
</div>

<style>
  .strength {
    --level: var(--border-strong);
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--fs-sm);
  }

  .strength[data-level="weak"] {
    --level: var(--danger);
  }

  .strength[data-level="fair"] {
    --level: var(--warn);
  }

  .strength[data-level="strong"] {
    --level: var(--ok);
  }

  .meter {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
  }

  .meter span {
    height: 4px;
    border-radius: var(--radius-2xs);
    background: var(--border);
  }

  .meter span.on {
    background: var(--level);
  }

  p {
    margin: 0;
  }

  .status {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
  }

  .label {
    font-weight: 600;
    color: var(--level);
  }

  .warning {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--text);
  }

  .warning :global(svg) {
    flex: none;
    color: var(--level);
  }

  .question {
    align-items: baseline;
    color: var(--danger);
  }

  .question :global(svg) {
    align-self: center;
  }

  .guidance {
    color: var(--text-2);
  }
</style>
