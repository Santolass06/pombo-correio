<script lang="ts">
  import { onMount } from "svelte";
  import { changeSetting, settings, type Change, type SettingsView } from "./api";
  import { texts } from "./texts";

  const t = texts.settings;

  let view = $state<SettingsView | null>(null);
  let error = $state("");

  onMount(() => {
    settings().then((v) => (view = v)).catch((e) => (error = String(e)));
  });

  async function change(to: Change) {
    error = "";
    try {
      view = await changeSetting(to);
    } catch (e) {
      error = String(e);
      view = await settings();
    }
  }
</script>

{#if error}
  <div class="card elev-sm" role="alert">{error}</div>
{/if}

{#if view}
  <div class="card elev-sm">
    <label class="card-title" for="person">{t.name.title}</label>
    <p id="person-body" class="text-muted" style="margin:var(--space-1) 0">{t.name.body}</p>
    <input
      id="person" class="input" autocomplete="name" maxlength="40" value={view.person} aria-describedby="person-body"
      onchange={(e) => change({ kind: "person", name: e.currentTarget.value })} />
    <div class="card-meta" role="status" style="margin-top: var(--space-1)">{t.name.shown(view.shown_as)}</div>
  </div>

  <div class="card elev-sm">
    <label class="row">
      <span class="card-title grow">{t.simple.title}</span>
      <input
        type="checkbox" class="switch" checked={view.simple_mode} aria-describedby="simple-body"
        onchange={(e) => change({ kind: "simple_mode", on: e.currentTarget.checked })} />
    </label>
    <p id="simple-body" class="text-muted" style="margin:var(--space-1) 0">{t.simple.body}</p>
    {#if view.simple_mode}
      <div class="card-meta">{view.people.length ? t.simple.choose : t.simple.nobody}</div>
      {#each view.people.filter((p) => !p.blocked) as p (p.fingerprint)}
        <label class="row" style="margin-top: var(--space-2)">
          <span class="grow truncate">{p.name}{p.member ? ` · ${t.member}` : ""}</span>
          <input
            type="checkbox" class="switch" checked={p.without_asking} aria-label={t.simple.from(p.name)}
            onchange={(e) => change({ kind: "without_asking", fingerprint: p.fingerprint, on: e.currentTarget.checked })} />
        </label>
      {/each}
    {/if}
  </div>

  <div class="card elev-sm">
    <label class="row">
      <span class="card-title grow">{t.hidden.title}</span>
      <input
        type="checkbox" class="switch" checked={view.hidden} aria-describedby="hidden-body"
        onchange={(e) => change({ kind: "hidden", on: e.currentTarget.checked })} />
    </label>
    <p id="hidden-body" class="text-muted" style="margin:var(--space-1) 0">{t.hidden.body}</p>
  </div>

  <div class="card elev-sm">
    <div class="card-title">{t.blocked.title}</div>
    <p class="text-muted" style="margin:var(--space-1) 0">{t.blocked.body}</p>
    {#if view.people.length === 0}
      <div class="card-meta">{t.blocked.nobody}</div>
    {/if}
    {#each view.people as p (p.fingerprint)}
      {@const label = p.blocked ? t.blocked.unblock : t.blocked.block}
      <div class="row" style="margin-top: var(--space-2)">
        <span class="grow truncate">{p.name}{p.member ? ` · ${t.member}` : ""}</span>
        <button
          class="btn btn-secondary" aria-label="{label} {p.name}"
          onclick={() => change({ kind: "blocked", fingerprint: p.fingerprint, on: !p.blocked })}>{label}</button>
      </div>
    {/each}
  </div>
{/if}
