<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    onEvent,
    cancel,
    acceptDevice,
    giveUpSend,
    rejectDevice,
    resumeSend,
    devices,
    isAndroid,
    sendAndroid,
    sendFile,
    sendShared,
    receptionState,
    identity,
    pendingShare,
    pending,
    readableSize,
    familyView,
    type Me,
    type Event,
    type SharedItem,
    type Neighbor,
  } from "./lib/api";
  import Family from "./lib/Family.svelte";
  import { merge, type Reception } from "./lib/reception";
  import { texts } from "./lib/texts";
  import { apply, type Transfer } from "./lib/transfers";

  let me = $state<Me | null>(null);
  let neighbors = $state<Neighbor[]>([]);
  let searching = $state(false);
  let reception = $state<Reception>({ state: "starting" });
  let transfers = $state<Transfer[]>([]);
  let tab = $state<"devices" | "transfers" | "family" | "settings">("devices");
  /** The `family.json` cannot be read or followed: it stays visible on every tab. */
  let familyProblem = $state<string | null>(null);
  /** Goes up with each invitation that arrives, so the Family tab refreshes. */
  let invitations = $state(0);
  let theme = $state<"auto" | "light" | "dark">("auto");
  let notice = $state("");
  /** Stays until the person closes it: passing notices do not cover it. */
  let alert = $state("");
  /** Sends stopped until the destination's safety number is compared. */
  let toConfirm = $state<Extract<Event, { kind: "to_confirm" }>[]>([]);
  /** Sends stopped until the destination accepts this device. */
  let waiting = $state<Extract<Event, { kind: "awaiting_acceptance" }>[]>([]);
  /** Devices not yet accepted that wanted to send here; one per device. */
  let requests = $state<Extract<Event, { kind: "request" }>[]>([]);
  /** Files another app shared here that have no destination yet. */
  let share = $state<SharedItem[]>([]);

  const inProgress = $derived(transfers.filter((t) => t.status === "running"));

  onMount(() => {
    let alive = true;
    const stop = { fn: () => {} };

    (async () => {
      // Listen first, then ask: the other way round, whatever happened between the
      // two would be lost.
      const off = await onEvent(handle);
      if (!alive) return off();
      stop.fn = off;
      const now = await receptionState();
      reception = merge(reception, now);
      // Cards waiting for a person survive reloading the window.
      for (const p of await pending()) handle(p);
      me = await identity();
      // What the move from an older version left to say.
      if (me.notices.length) alert = me.notices.join(" ");
      familyProblem = (await familyView()).problem;
      search();
      checkShare();
    })().catch((error) => (notice = String(error)));

    // A share with the app already open remounts nothing: Android brings the
    // activity to the front and the WebView becomes visible again. It is the
    // only sign we get that something new is waiting.
    document.addEventListener("visibilitychange", onReturn);

    // Periodic re-search: mDNS discovery is not instant, and a device that only
    // opens the app after us would not show up until "Procurar" was pressed.
    // While on the devices screen, it refreshes silently so the list fills in on
    // its own.
    const timer = setInterval(() => {
      if (tab === "devices" && !searching) search(true);
    }, 4000);

    return () => {
      alive = false;
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onReturn);
      stop.fn();
    };
  });

  function onReturn() {
    if (document.visibilityState === "visible") checkShare();
  }

  /** Asks Rust whether another app shared files here. */
  async function checkShare() {
    try {
      const fresh = await pendingShare();
      if (fresh.length === 0) return;
      share = fresh;
      // Whoever shared already chose *what*; what is missing is *where to*.
      tab = "devices";
      search(true);
    } catch (error) {
      notice = String(error);
    }
  }

  function handle(e: Event) {
    if (e.kind === "reception") {
      reception = merge(reception, e);
      return;
    }

    if (e.kind === "invitation") {
      tab = "family";
      invitations++;
      return;
    }

    if (e.kind === "alert") {
      alert = e.text;
      return;
    }

    // A waiting send has a single card, per destination; the reason may change
    // (number compared, now it needs to be accepted), and the new card replaces
    // the old one.
    if (e.kind === "to_confirm" || e.kind === "awaiting_acceptance") {
      toConfirm = toConfirm.filter((p) => p.key !== e.key);
      waiting = waiting.filter((p) => p.key !== e.key);
      if (e.kind === "to_confirm") toConfirm = [...toConfirm, e];
      else waiting = [...waiting, e];
      return;
    }

    if (e.kind === "request") {
      requests = [...requests.filter((p) => p.fingerprint !== e.fingerprint), e];
      return;
    }

    if (e.kind === "destination") {
      notice = `A falar com ${e.name}`;
      return;
    }

    const changed = apply(transfers, e);
    transfers = changed.transfers;
    if (e.kind === "offer") tab = "transfers";
    if (changed.notice) notice = changed.notice;
  }

  async function search(quiet = false) {
    // A silent refresh does not light up "À procura...", so the list does not
    // flicker every 4 seconds; only the user's explicit request does.
    if (!quiet) searching = true;
    try {
      neighbors = await devices();
    } catch (error) {
      if (!quiet) notice = String(error);
    } finally {
      searching = false;
    }
  }

  async function sendTo(destination: Neighbor) {
    try {
      if (share.length > 0) {
        // The share is only dropped after acceptance: if the destination is not
        // available, the files keep waiting so another can be tried.
        await sendShared(destination, share);
        share = [];
        return;
      }
      if (isAndroid()) {
        // The picker opens on the Rust side; it returns at once, the send goes on
        // through events.
        await sendAndroid(destination);
        return;
      }
      const chosen = await open({ multiple: false, title: "O que queres enviar?" });
      if (typeof chosen !== "string") return;
      await sendFile(chosen, destination);
    } catch (error) {
      notice = String(error);
    }
  }

  async function decide(key: string, equal: boolean) {
    const p = toConfirm.find((x) => x.key === key);
    toConfirm = toConfirm.filter((x) => x.key !== key);
    if (!p) return;
    try {
      if (equal) await resumeSend(key, p.safety_number);
      else await giveUpSend(key);
    } catch (error) {
      notice = String(error);
    }
  }

  async function tryAgain(key: string, yes: boolean) {
    waiting = waiting.filter((x) => x.key !== key);
    try {
      if (yes) await resumeSend(key, null);
      else await giveUpSend(key);
    } catch (error) {
      notice = String(error);
    }
  }

  // The card only goes away after the decision is made: if the acceptance does
  // not save, it stays visible to try again.
  async function answer(fingerprint: string, accepts: boolean) {
    try {
      if (accepts) {
        await acceptDevice(fingerprint);
        notice = texts.request.accepted;
      } else await rejectDevice(fingerprint);
      requests = requests.filter((x) => x.fingerprint !== fingerprint);
    } catch (error) {
      notice = String(error);
    }
  }

  function throughput(t: Transfer): string {
    return t.speed > 0 ? `${readableSize(t.speed)}/s` : "";
  }

  function percentage(t: Transfer): number {
    return Math.round((t.done / Math.max(t.total, 1)) * 100);
  }

  function switchTheme() {
    theme = theme === "auto" ? "dark" : theme === "dark" ? "light" : "auto";
    const root = document.documentElement;
    if (theme === "auto") root.removeAttribute("data-theme");
    else root.setAttribute("data-theme", theme);
  }
</script>

<div class="app">
  <nav class="nav row">
    <strong class="nav-brand">Pombo-Correio</strong>
    <button class="btn btn-ghost" onclick={switchTheme}>
      Tema: {theme === "auto" ? "automático" : theme === "dark" ? "escuro" : "claro"}
    </button>
  </nav>

  <div class="tabs seg" role="tablist">
    <button
      class="seg-opt btn" role="tab" aria-selected={tab === "devices"}
      onclick={() => (tab = "devices")}>Dispositivos</button>
    <button
      class="seg-opt btn" role="tab" aria-selected={tab === "transfers"}
      onclick={() => (tab = "transfers")}>
      Transferências{inProgress.length ? ` (${inProgress.length})` : ""}
    </button>
    <button
      class="seg-opt btn" role="tab" aria-selected={tab === "family"}
      onclick={() => (tab = "family")}>{texts.family.tab}</button>
    <button
      class="seg-opt btn" role="tab" aria-selected={tab === "settings"}
      onclick={() => (tab = "settings")}>Definições</button>
  </div>

  {#if reception.state === "failed"}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>Este dispositivo não está a receber.</strong>
      <div class="card-meta text-muted">{reception.error}</div>
    </div>
  {/if}

  {#if familyProblem && tab !== "family"}
    <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
      <span class="grow"><strong>{texts.family.problem}:</strong> {familyProblem}</span>
      <button class="btn btn-ghost" onclick={() => (tab = "family")}>{texts.family.tab}</button>
    </div>
  {/if}

  {#if alert}
    <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
      <span class="grow">{alert}</span>
      <button class="btn btn-ghost" onclick={() => (alert = "")}>Fechar</button>
    </div>
  {/if}

  {#each toConfirm as p (p.key)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      {#if p.changed}
        <strong>{texts.confirm.changedTitle(p.name)}</strong>
        <p class="text-muted" style="margin:var(--space-1) 0">{texts.confirm.changedBody}</p>
      {:else}
        <strong>{texts.confirm.title(p.name)}</strong>
        <p class="text-muted" style="margin:var(--space-1) 0">{texts.confirm.body}</p>
      {/if}
      <div class="safety-number">{p.safety_number}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => decide(p.key, false)}>{texts.confirm.no}</button>
        <button class="btn btn-primary" onclick={() => decide(p.key, true)}>{texts.confirm.yes}</button>
      </div>
    </div>
  {/each}

  {#each requests as p (p.fingerprint)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{texts.request.title(p.name, p.file, readableSize(p.size))}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{texts.request.body}</p>
      <div class="safety-number">{p.safety_number}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => answer(p.fingerprint, false)}>{texts.request.no}</button>
        <button class="btn btn-primary" onclick={() => answer(p.fingerprint, true)}>{texts.request.yes}</button>
      </div>
    </div>
  {/each}

  {#each waiting as p (p.key)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{texts.waiting.title(p.name)}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{texts.waiting.body}</p>
      <div class="safety-number">{p.my_number}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => tryAgain(p.key, false)}>{texts.waiting.no}</button>
        <button class="btn btn-primary" onclick={() => tryAgain(p.key, true)}>{texts.waiting.yes}</button>
      </div>
    </div>
  {/each}

  {#if notice}
    <div class="card elev-sm row" style="margin-bottom: var(--space-4)">
      <span class="grow">{notice}</span>
      <button class="btn btn-ghost" onclick={() => (notice = "")}>Fechar</button>
    </div>
  {/if}

  {#if tab === "devices"}
    {#if share.length > 0}
      <div class="card elev-sm row" style="margin-bottom: var(--space-4)">
        <div class="grow">
          <div class="card-title truncate">
            {share.length === 1 ? share[0].name : `${share.length} ficheiros`}
          </div>
          <div class="card-meta text-muted">Escolhe para onde enviar.</div>
        </div>
        <button class="btn btn-ghost" onclick={() => (share = [])}>Cancelar</button>
      </div>
    {/if}

    <div class="row" style="margin-bottom: var(--space-4)">
      <h2 class="grow" style="margin:0">Os teus dispositivos</h2>
      <!-- Wrapped on purpose: passed directly, `onclick` hands the mouse event over as `quiet`, which being an object counts as true; the button never lit up "À procura..." and errors died silently. -->
      <button class="btn btn-secondary" onclick={() => search()} disabled={searching}>
        {searching ? "À procura..." : "Procurar"}
      </button>
    </div>

    {#if neighbors.length === 0}
      <div class="card elev-sm empty">
        <h3>Ainda não há nenhum dispositivo à espera</h3>
        <p class="text-muted">
          Abre o Pombo-Correio noutro aparelho, na mesma rede. Aparece aqui sozinho.
        </p>
      </div>
    {:else}
      <div class="list">
        {#each neighbors as v (v.address)}
          <div class="card elev-sm row">
            <div class="grow">
              <div class="card-title truncate">{v.name}</div>
              <div class="card-meta text-muted truncate">{v.address}</div>
            </div>
            <button class="btn btn-primary btn-block-mobile" onclick={() => sendTo(v)}>
              {share.length > 0 ? "Enviar aqui" : "Enviar ficheiro"}
            </button>
          </div>
        {/each}
      </div>
    {/if}

  {:else if tab === "transfers"}
    {#if transfers.length === 0}
      <div class="card elev-sm empty">
        <h3>Nada a acontecer</h3>
        <p class="text-muted">Os envios e as receções aparecem aqui.</p>
      </div>
    {:else}
      <div class="list">
        {#each transfers as t (t.key)}
          <div class="card elev-sm">
            <div class="row">
              <div class="grow">
                <div class="card-title truncate">{t.file}</div>
                <div class="card-meta text-muted">{readableSize(t.size)}</div>
              </div>
              <span class="tag {t.status === 'running' || t.status === 'done' ? 'tag-accent' : 'tag-outline'}">
                {t.status === "done"
                  ? "Concluído"
                  : t.status === "failed"
                    ? "Falhou"
                    : t.status === "cancelled"
                      ? "Cancelado"
                      : "A passar"}
              </span>
            </div>

            {#if t.status === "running"}
              <div class="bar" style="margin-top: var(--space-3)">
                <div style="width: {percentage(t)}%"></div>
              </div>
              <div class="row" style="margin-top: var(--space-2)">
                <div class="card-meta text-muted grow">
                  {percentage(t)}% · {t.done}/{t.total} blocos{throughput(t) ? ` · ${throughput(t)}` : ""}
                </div>
                <button class="btn btn-ghost" onclick={() => cancel(t.key)}>Cancelar</button>
              </div>
            {/if}

            {#if t.detail}
              <div class="card-meta text-muted truncate" style="margin-top: var(--space-2)">
                {t.detail}
              </div>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

  {:else if tab === "family"}
    <Family onChange={(v) => (familyProblem = v.problem)} {neighbors} reload={invitations} />

  {:else}
    <h2 style="margin-top:0">Definições</h2>
    <div class="list">
      <div class="card elev-sm">
        <div class="card-title">Este dispositivo</div>
        <div class="card-meta text-muted">{me?.name ?? "..."}</div>
      </div>

      <div class="card elev-sm">
        <div class="card-title">Número de segurança</div>
        <p class="text-muted" style="margin:var(--space-1) 0">
          Serve para confirmar, ao telefone, que é mesmo contigo que estão a falar.
        </p>
        <div class="safety-number">{me?.safety_number ?? ""}</div>
      </div>

      <div class="card elev-sm">
        <div class="card-title">Receção</div>
        <div class="card-meta text-muted">
          {#if reception.state === "listening"}
            À escuta na porta {reception.port}.
            {reception.announced
              ? "Visível na rede local."
              : "Sem anúncio na rede — os outros têm de escrever o endereço."}
          {:else if reception.state === "failed"}
            Parada: {reception.error}
          {:else}
            A arrancar...
          {/if}
        </div>
      </div>
    </div>
  {/if}
</div>
