<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { guestCancel, guestLinks, guestMake, guestStop, isAndroid, readableSize, type Fresh, type GuestLink } from "./api";
  import { said, texts } from "./texts";
  import { every } from "./timing";

  let { hasRelay, onFamily }: { hasRelay: boolean; onFamily: () => void } = $props();

  const t = texts.guests;
  const LOOK_AGAIN = 15_000;

  let links = $state<GuestLink[]>([]);
  let fresh = $state<Fresh | null>(null);
  let withPin = $state(false);
  let percent = $state<number | null>(null);
  let error = $state("");
  let copied = $state("");
  let looking = false;

  onMount(() => {
    void guestLinks(false).then((saved) => (links = saved)).then(look);
    return every(LOOK_AGAIN, () => {
      if (document.visibilityState === "visible" && links.some((l) => l.state === "open")) void look();
    });
  });

  async function look() {
    if (looking) return;
    looking = true;
    try {
      const seen = await guestLinks(true);
      links = seen;
    } finally {
      looking = false;
    }
  }

  async function make() {
    error = "";
    const file = isAndroid() ? null : await open({ multiple: false, title: texts.send.pick });
    if (!isAndroid() && typeof file !== "string") return;
    percent = 0;
    try {
      const made = await guestMake(file, withPin, (now) => (percent = now));
      if (made) fresh = made;
      links = await guestLinks(false);
    } catch (e) {
      error = String(e);
    } finally {
      percent = null;
    }
  }

  async function remove(number: string) {
    error = "";
    try {
      links = await guestCancel(number);
    } catch (e) {
      error = String(e);
    }
  }

  async function copy(link: GuestLink) {
    try {
      await navigator.clipboard.writeText(link.link ?? "");
      copied = link.number;
    } catch {
      copied = "";
      error = t.notCopied;
    }
  }

  function standing(l: GuestLink) {
    if (l.state !== "open") return t.ended[l.state];
    if (!l.whole) return t.notWhole;
    return `${l.opened ? t.opened : t.notOpened} · ${t.left(l.seconds_left)}`;
  }
</script>

<h2>{t.title}</h2>
<section class="card" aria-label={t.title}>
  {#if !hasRelay}
    <p>{t.noRelay}</p>
    <div class="choices"><button class="btn btn-secondary" onclick={onFamily}>{t.seeRelay}</button></div>
  {:else}
    <p>{t.body}</p>
    {#if percent === null}
      <label class="row">
        <span class="card-title grow">{t.pin.title}</span>
        <input type="checkbox" class="switch" bind:checked={withPin} aria-describedby="guest-pin-body" />
      </label>
      <p id="guest-pin-body" class="card-meta text-muted">{t.pin.body}</p>
      <div class="choices"><button id="make-link" class="btn btn-primary" onclick={make}>{t.make}</button></div>
    {:else}
      <div class="bar" role="progressbar" aria-label={t.make} aria-valuenow={percent}><div style="width: {percent}%"></div></div>
      <div class="row">
        <span class="grow" role="status">{t.making(percent)}</span>
        <button class="btn btn-ghost" onclick={() => guestStop()}>{texts.cancel}</button>
      </div>
    {/if}
  {/if}
  {#if error}<p role="alert">{said(error)}</p>{/if}
</section>

{#each links as l (l.number)}
  {@const removing = l.state === "open" ? texts.cancel : t.remove}
  <div class="card">
    <div class="card-title break">{l.file}</div>
    <div class="card-meta text-muted">{readableSize(l.size)}{l.has_pin ? ` · ${t.withPin}` : ""}</div>
    <p class="card-meta">{standing(l)}</p>
    {#if l.link}
      <input class="input" readonly value={l.link} aria-label={t.link(l.file)} onfocus={(e) => e.currentTarget.select()} />
      {#if fresh?.number === l.number && fresh.pin}
        <p>{t.yourPin}</p>
        <div class="safety-number">{fresh.pin}</div>
      {/if}
    {/if}
    <div class="choices">
      {#if l.link}<button class="btn btn-secondary" aria-label="{t.copy}: {l.file}" onclick={() => copy(l)}>{t.copy}</button>{/if}
      <button class="btn btn-ghost" aria-label="{removing} {l.file}" onclick={() => remove(l.number)}>{removing}</button>
    </div>
    {#if copied === l.number}<p role="status" class="card-meta">{t.copied}</p>{/if}
  </div>
{/each}
