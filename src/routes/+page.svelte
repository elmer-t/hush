<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api, LOCKED_EVENT, LOCKING_EVENT, type LockReason, type VaultInfo } from "$lib/api";
  import ClosingScreen from "$lib/ClosingScreen.svelte";
  import { closing, type LockProgress } from "$lib/closing.svelte";
  import Unlock from "$lib/Unlock.svelte";
  import Workspace from "$lib/Workspace.svelte";

  const query = new URLSearchParams(location.search);
  const lockReason = query.get("locked") as LockReason | null;
  // How long the last lock took, step by step (#306). Durations only.
  const lockTook = query.get("took");

  let vault = $state<VaultInfo | null>(null);
  let ready = $state(false);

  onMount(() => {
    // Reloading on lock discards every piece of frontend state that could hold note content.
    const unlisten = listen<LockReason>(LOCKED_EVENT, (e) => {
      const took = closing.summary();
      location.replace(`/?locked=${e.payload}${took ? `&took=${encodeURIComponent(took)}` : ""}`);
    });
    // Hides the notes the moment a lock starts, and says what it waits for (#306).
    const unlistenLocking = listen<LockProgress>(LOCKING_EVENT, (e) => closing.progress(e.payload));
    api.vaultStatus().then((v) => {
      vault = v;
      ready = true;
    });
    return () => {
      void unlisten.then((stop) => stop());
      void unlistenLocking.then((stop) => stop());
    };
  });
</script>

{#if ready}
  {#if vault}
    <Workspace {vault} />
    {#if closing.hidden}
      <ClosingScreen />
    {/if}
  {:else}
    <Unlock {lockReason} {lockTook} onunlock={(v) => (vault = v)} />
  {/if}
{/if}
