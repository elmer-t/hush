<script lang="ts">
  // The question a custom theme is on trial under (#256), and the notice when the stored
  // theme could not be loaded. Part of the root layout, so it shows over every view. A theme
  // can hide this: the countdown in `userTheme.svelte.ts` then removes the theme anyway.
  import Icon from "$lib/Icon.svelte";
  import { errorMessage } from "$lib/api";
  import { chooseNoTheme, keepTheme, userTheme } from "$lib/userTheme.svelte";

  let error = $state("");

  /** Gives the answer; one that could not be carried out is shown in place of the question's error line. */
  async function answer(act: () => Promise<void>) {
    error = "";
    try {
      await act();
    } catch (e) {
      error = errorMessage(e);
    }
  }
</script>

{#if userTheme.trial}
  {@const trial = userTheme.trial}
  <div class="keep" data-hush="theme-keep" role="alertdialog" aria-labelledby="theme-keep-h" aria-describedby="theme-keep-text">
    <h2 id="theme-keep-h">Keep this theme?</h2>
    <div id="theme-keep-text">
      <p>
        <strong>{trial.name}</strong> goes away again in <span class="seconds">{trial.secondsLeft}</span>
        {trial.secondsLeft === 1 ? "second" : "seconds"} unless you keep it.
      </p>
      {#if trial.hosts.length > 0}
        <p class="online">
          <Icon name="warning" size={14} />
          <span>
            This theme refers to content on the internet (<strong>{trial.hosts.join(", ")}</strong>). Hush does not
            load it. Put the files in the themes folder instead.
          </span>
        </p>
      {/if}
      <p class="muted">A theme can hide or imitate parts of Hush, including warnings. Keep only one you wrote or have read.</p>
    </div>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" onclick={() => answer(chooseNoTheme)}>Remove it</button>
      <button type="button" class="primary" onclick={() => answer(keepTheme)}>Keep theme</button>
    </div>
  </div>
{:else if userTheme.notice || error}
  <div class="keep" data-hush="theme-notice" role="status">
    <p>{userTheme.notice || error}</p>
    <div class="actions">
      <button type="button" onclick={() => ((userTheme.notice = ""), (error = ""))}>OK</button>
    </div>
  </div>
{/if}

<style>
  /* System colours, not the app's tokens: a theme that sets some tokens and not others
     (a light text on the built-in white, say) must not make this question unreadable.
     A theme can still restyle it on purpose; the countdown is what protects then. */
  .keep {
    position: fixed;
    right: 16px;
    bottom: 16px;
    z-index: 1000;
    width: min(380px, calc(100vw - 32px));
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 14px 16px;
    border: 1px solid CanvasText;
    border-radius: var(--radius-lg);
    color-scheme: light;
    color: CanvasText;
    background: Canvas;
    box-shadow: var(--shadow);
    font-size: var(--fs-md);
  }

  :global(:root[data-theme="dark"]) .keep {
    color-scheme: dark;
  }

  .keep button {
    color: ButtonText;
    background: ButtonFace;
    border: 1px solid ButtonBorder;
  }

  .keep button.primary {
    border-color: CanvasText;
    font-weight: 600;
  }

  h2 {
    margin: 0;
    font-size: var(--fs-lg);
  }

  p {
    margin: 0 0 6px;
  }

  .seconds {
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }

  .online {
    display: flex;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid CanvasText;
    border-radius: var(--radius-md);
  }

  .online :global(svg) {
    flex: none;
    margin-top: 2px;
  }

  .muted {
    font-size: var(--fs-sm);
    color: GrayText;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
