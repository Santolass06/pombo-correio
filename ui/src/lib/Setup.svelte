<script lang="ts">
  import { onMount } from "svelte";
  import { changeSetting, updates, type SettingsView } from "./api";
  import { said, texts } from "./texts";

  let { view, onDone }: { view: SettingsView; onDone: (customise: boolean) => void } = $props();

  const t = texts.setup;
  let updatable = $state(false);
  onMount(async () => {
    updatable = (await updates()).possible;
  });
  const summary = $derived([
    t.asks,
    view.folder ? t.folder(view.folder) : t.downloads,
    t.mobile,
    t.notices,
    ...(updatable ? [t.updates] : []),
    t.seen,
  ]);
  let name = $state("");
  let error = $state("");
  let busy = $state(false);

  async function use(customise: boolean) {
    error = "";
    busy = true;
    try {
      if (name.trim()) await changeSetting({ kind: "person", name });
      await changeSetting({ kind: "set_up" });
      onDone(customise);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="card elev-sm" aria-labelledby="setup-title">
  <h2 id="setup-title">{t.title}</h2>
  <label class="card-title" for="setup-name">{t.name}</label>
  <p id="setup-name-body" class="text-muted">{t.nameBody}</p>
  <input id="setup-name" class="input" autocomplete="name" maxlength="40" bind:value={name} aria-describedby="setup-name-body" />
  <h3 class="card-title" style="margin-top: var(--space-3)">{t.summary}</h3>
  <ul class="summary">
    {#each summary as line (line)}<li>{line}</li>{/each}
  </ul>
  <p class="text-muted">{t.later}</p>
  {#if error}<p role="alert">{said(error)}</p>{/if}
  <div class="row">
    <span class="grow"></span>
    <button class="btn btn-secondary" disabled={busy} onclick={() => use(true)}>{t.customise}</button>
    <button id="use-these" class="btn btn-primary" disabled={busy} onclick={() => use(false)}>{t.use}</button>
  </div>
</section>
