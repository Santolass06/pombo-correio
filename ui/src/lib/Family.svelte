<script lang="ts">
  // The Family tab: create, view and administer. The logic is in Rust
  // (`net::panel`); here it is only shown and asked.
  import { onMount } from "svelte";
  import {
    familyOpenFile,
    familyAcceptInvitation,
    familyRatePassword,
    familyCancel,
    familyBegin,
    familyConfirm,
    familyCreate,
    familyGiveUp,
    familyEnroll,
    familyAppointThis,
    familyWhoIs,
    familyRejectInvitation,
    familyRepair,
    familyRemove,
    familyRevoke,
    familyRevokeByName,
    familyLeave,
    familySuggest,
    familyValidity,
    familyView,
    type Root,
    type FamilyView,
    type Neighbor,
  } from "./api";
  import { dateOf, sentence } from "./family";
  import { texts } from "./texts";

  let {
    onChange,
    neighbors = [],
    reload = 0,
  }: { onChange: (v: FamilyView) => void; neighbors?: Neighbor[]; reload?: number } = $props();

  const t = texts.family;
  const VALIDITIES = [30, 90, 365, null] as const;

  let view = $state<FamilyView | null>(null);
  let error = $state("");
  let notice = $state("");
  let busy = $state(false);

  // Creating: start → code → confirm → file.
  let step = $state<"start" | "code" | "confirm" | "file">("start");
  let groups = $state<string[]>([]);
  let ask = $state<[number, number]>([1, 2]);
  let typed = $state<[string, string]>(["", ""]);
  let withFile = $state(false);
  let suggested = $state("");
  let password = $state("");
  let repeated = $state("");
  let weak = $state<string | null>(null);

  // An entry that needs the root waits for it here.
  let needsRoot = $state<{ title: string; doIt: (r: Root) => Promise<FamilyView> } | null>(null);
  let source = $state<"paper" | "file">("paper");
  let rootCode = $state("");
  let fileReady = $state(false);
  let filePassword = $state("");

  /** The fingerprint of the member to revoke, after the first tap. */
  let revoking = $state<string | null>(null);
  /** Revoke by name, when the panel shows only part of the members. */
  let nameToRevoke = $state("");
  /** The first tap on «Sair» arms; the second, right after, leaves. */
  let leaving = $state(false);

  /** Enrolling: the chosen device and the number it showed. */
  let enrolling = $state<{ destination: Neighbor; name: string; number: string } | null>(null);

  // An invitation arrived with the tab open.
  $effect(() => {
    if (reload > 0) refresh();
  });

  const checkWhoIs = (destination: Neighbor) =>
    run(async () => {
      const q = await familyWhoIs(destination);
      enrolling = { destination, name: q.nome, number: q.numero_seguranca };
    });

  const enroll = () =>
    run(async () => {
      if (!enrolling) return;
      const { destination, name, number } = enrolling;
      show(await familyEnroll(destination, number));
      enrolling = null;
      notice = t.enroll.invited(name);
    });

  onMount(() => {
    refresh();
    // Leaving the tab drops whatever was half-done: the root does not stay in
    // memory for nothing.
    return () => void familyGiveUp();
  });

  function show(v: FamilyView) {
    view = v;
    onChange(v);
  }

  async function refresh() {
    try {
      show(await familyView());
    } catch (e) {
      error = String(e);
    }
  }

  /** Runs an action, with the button disabled and the error visible. Any action
   * disarms a «Revogar» that was waiting for the second tap. */
  async function run(f: () => Promise<void>) {
    error = "";
    revoking = null;
    busy = true;
    try {
      await f();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  const begin = () =>
    run(async () => {
      const c = await familyBegin();
      groups = c.grupos;
      ask = c.pedir;
      typed = ["", ""];
      step = "code";
    });

  const confirm = () =>
    run(async () => {
      await familyConfirm(typed);
      // The code no longer needs to be on screen.
      groups = [];
      suggested = await familySuggest();
      step = "file";
    });

  async function rate() {
    weak = password ? await familyRatePassword(password) : null;
  }

  const create = () =>
    run(async () => {
      const r = await familyCreate(withFile ? password || suggested : null);
      if (!r) return; // gave up on the picker: nothing changed, it can try again
      clearCreation();
      if (r.aviso) notice = r.aviso;
      show(r.vista);
    });

  function clearCreation() {
    step = "start";
    groups = [];
    typed = ["", ""];
    withFile = false;
    suggested = password = repeated = "";
    weak = null;
  }

  async function giveUp() {
    clearCreation();
    await familyGiveUp();
  }

  const chosenPassword = $derived(password || suggested);
  const canCreate = $derived(
    !withFile || (password === "" ? repeated === suggested : repeated === password && !weak),
  );

  // --- The root ---

  function withRoot(title: string, doIt: (r: Root) => Promise<FamilyView>) {
    needsRoot = { title, doIt };
    source = "paper";
    rootCode = filePassword = "";
    fileReady = false;
  }

  const pickFile = () =>
    run(async () => {
      fileReady = await familyOpenFile();
    });

  const useRoot = () =>
    run(async () => {
      if (!needsRoot) return;
      const root: Root =
        source === "paper"
          ? { tipo: "papel", codigo: rootCode }
          : { tipo: "ficheiro", palavra_passe: filePassword };
      show(await needsRoot.doIt(root));
      closeRoot();
    });

  function closeRoot() {
    needsRoot = null;
    rootCode = filePassword = "";
    fileReady = false;
    void familyGiveUp();
  }

  const act = (f: () => Promise<FamilyView>) =>
    run(async () => {
      show(await f());
    });

  let disarm: ReturnType<typeof setTimeout> | undefined;

  function revoke(fingerprint: string) {
    if (revoking !== fingerprint) {
      revoking = fingerprint;
      // The second tap must come right away: armed forever, a distracted click
      // later would revoke without warning.
      clearTimeout(disarm);
      disarm = setTimeout(() => (revoking = null), 8000);
      return;
    }
    act(() => familyRevoke(fingerprint));
  }

  function revokeByName() {
    const name = nameToRevoke.trim();
    if (revoking !== `nome:${name}`) {
      revoking = `nome:${name}`;
      clearTimeout(disarm);
      disarm = setTimeout(() => (revoking = null), 8000);
      return;
    }
    nameToRevoke = "";
    act(() => familyRevokeByName(name));
  }

  function leave() {
    if (!leaving) {
      leaving = true;
      clearTimeout(disarm);
      disarm = setTimeout(() => (leaving = false), 8000);
      return;
    }
    leaving = false;
    act(familyLeave);
  }

  const repair = () =>
    run(async () => {
      const [v, copy] = await familyRepair();
      show(v);
      notice = t.repaired(copy);
    });
</script>

{#if view?.problema}
  <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
    <strong>{t.problem}</strong>
    <div class="card-meta text-muted">{view.problema}</div>
    {#if view.painel}
      <button class="btn btn-secondary" style="margin-top: var(--space-3)" disabled={busy} onclick={repair}>
        {t.repair}
      </button>
    {/if}
  </div>
{/if}

{#if error}
  <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
    <span class="grow">{error}</span>
    <button class="btn btn-ghost" onclick={() => (error = "")}>Fechar</button>
  </div>
{/if}

{#if notice}
  <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
    <span class="grow">{notice}</span>
    <button class="btn btn-ghost" onclick={() => (notice = "")}>Fechar</button>
  </div>
{/if}

{#if needsRoot}
  <div class="card elev-sm" style="margin-bottom: var(--space-4)">
    <div class="card-title">{t.root.title}: {needsRoot.title}</div>
    <div class="row" style="margin: var(--space-3) 0">
      <button class="btn {source === 'paper' ? 'btn-secondary' : 'btn-ghost'}" onclick={() => (source = "paper")}>
        {t.root.paper}
      </button>
      <button class="btn {source === 'file' ? 'btn-secondary' : 'btn-ghost'}" onclick={() => (source = "file")}>
        {t.root.file}
      </button>
    </div>
    {#if source === "paper"}
      <label class="card-meta text-muted" for="root-code">{t.root.code}</label>
      <textarea
        id="root-code" class="input" autocomplete="off" spellcheck="false" autocapitalize="characters"
        bind:value={rootCode}></textarea>
    {:else}
      <button class="btn btn-secondary" onclick={pickFile} disabled={busy}>{t.root.choose}</button>
      {#if fileReady}
        <p class="card-meta text-muted">{t.root.chosen}</p>
        <label class="card-meta text-muted" for="file-password">{t.root.password}</label>
        <input id="file-password" class="input" type="password" autocomplete="off" bind:value={filePassword} />
      {/if}
    {/if}
    <div class="row" style="margin-top: var(--space-3)">
      <span class="grow card-meta text-muted">{busy && source === "file" ? t.root.opening : ""}</span>
      <button class="btn btn-ghost" onclick={closeRoot}>{t.giveUp}</button>
      <button
        class="btn btn-primary" onclick={useRoot}
        disabled={busy || (source === "paper" ? !rootCode.trim() : !fileReady || !filePassword)}>
        {t.root.continue}
      </button>
    </div>
  </div>
{/if}

{#if view && !view.painel}
  {#each view.convites as c (c.impressao)}
    <div class="card elev-sm" style="margin-bottom: var(--space-4)">
      <div class="card-title">{t.invitation.title(c.nome)}</div>
      <p class="text-muted">{t.invitation.from(c.administrador, c.familia, dateOf(c.atualizada))}</p>
      <p class="text-muted">{t.invitation.body}</p>
      <div class="safety-number">{c.numero_seguranca}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" disabled={busy}
          onclick={() => act(() => familyRejectInvitation(c.impressao))}>{t.invitation.reject}</button>
        <button class="btn btn-primary" disabled={busy}
          onclick={() => act(() => familyAcceptInvitation(c.impressao))}>{t.invitation.accept}</button>
      </div>
    </div>
  {/each}
  {#if step === "start"}
    <div class="card elev-sm empty">
      <h3>{t.noFamily.title}</h3>
      <p class="text-muted">{t.noFamily.body}</p>
      <button class="btn btn-primary" onclick={begin} disabled={busy || !!view.problema}>
        {t.noFamily.create}
      </button>
    </div>
  {:else if step === "code"}
    <div class="card elev-sm">
      <div class="card-title">{t.code.title}</div>
      <p class="text-muted">{t.code.body}</p>
      <ol class="groups">
        {#each groups as g, i (i)}
          <li><span class="text-muted">{i + 1}</span> <code>{g}</code></li>
        {/each}
      </ol>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={giveUp}>{t.giveUp}</button>
        <button class="btn btn-primary" onclick={() => (step = "confirm")}>{t.code.written}</button>
      </div>
    </div>
  {:else if step === "confirm"}
    <div class="card elev-sm">
      <div class="card-title">{t.confirm.title}</div>
      {#each ask as n, i (n)}
        <label class="card-meta text-muted" for="group-{i}">{t.confirm.group(n)}</label>
        <input
          id="group-{i}" class="input" autocomplete="off" spellcheck="false" autocapitalize="characters"
          maxlength="7" bind:value={typed[i]} />
      {/each}
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={giveUp}>{t.giveUp}</button>
        <button class="btn btn-primary" onclick={confirm} disabled={busy || !typed[0] || !typed[1]}>
          {t.confirm.button}
        </button>
      </div>
    </div>
  {:else}
    <div class="card elev-sm">
      <div class="card-title">{t.file.title}</div>
      <p class="text-muted">{t.file.body}</p>
      <label class="row"><input type="checkbox" bind:checked={withFile} /> {t.file.want}</label>
      {#if withFile}
        <p class="card-meta text-muted">{t.file.suggested}</p>
        <div class="safety-number">{suggested}</div>
        <label class="card-meta text-muted" for="new-password">{t.file.password}</label>
        <input
          id="new-password" class="input" type="password" autocomplete="new-password" placeholder={suggested}
          bind:value={password} oninput={rate} />
        {#if weak}<p class="card-meta text-muted">{weak}</p>{/if}
        <label class="card-meta text-muted" for="password-again">{t.file.repeat}</label>
        <input id="password-again" class="input" type="password" autocomplete="new-password" bind:value={repeated} />
        {#if repeated && repeated !== chosenPassword}<p class="card-meta text-muted">{t.file.different}</p>{/if}
      {/if}
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={giveUp}>{t.giveUp}</button>
        <button class="btn btn-primary" onclick={create} disabled={busy || !canCreate}>
          {busy ? t.file.creating : t.file.create}
        </button>
      </div>
    </div>
  {/if}
{:else if view?.painel}
  {@const p = view.painel}
  <div class="list">
    <div class="card elev-sm">
      <div class="card-title">{t.tab} {p.familia}</div>
      {#if p.expirada}
        <div class="card-meta" role="alert"><strong>{t.validity.expired}</strong></div>
      {:else}
        <div class="card-meta text-muted">
          {p.resta_dias === null ? t.validity.neverExpires : t.validity.remaining(p.resta_dias)}
        </div>
      {/if}
      {#if p.validade === null}<div class="card-meta text-muted">{t.validity.neverWarning}</div>{/if}
      {#if p.desconhecida}
        <div class="card-meta" role="alert"><strong>{t.unknown}</strong></div>
        {#if !p.administro}
          <div class="row" style="margin-top: var(--space-2)">
            <span class="grow"></span>
            <button class="btn {leaving ? 'btn-primary' : 'btn-ghost'}" disabled={busy} onclick={leave}>
              {leaving ? t.leaveConfirm : t.leave}
            </button>
          </div>
        {/if}
      {/if}
      <div class="card-meta text-muted">{t.others}</div>
      {#if p.administro}
        <div class="row" style="margin-top: var(--space-3); flex-wrap: wrap">
          <span class="card-meta text-muted grow">{t.validity.title}</span>
          {#each VALIDITIES as d (d)}
            <button
              class="btn {p.validade === d ? 'btn-secondary' : 'btn-ghost'}"
              disabled={busy || p.validade === d} onclick={() => act(() => familyValidity(d))}>
              {t.validity.option(d)}
            </button>
          {/each}
        </div>
      {/if}
    </div>

    <div class="card elev-sm">
      <div class="card-title">{t.admins}</div>
      {#each p.administradores as a (a.chave)}
        <div class="row" style="margin-top: var(--space-2); flex-wrap: wrap">
          <span class="grow truncate">{a.nome} <code class="text-muted">{a.chave.slice(0, 8)}</code>
            {#if a.este}<span class="tag tag-outline">{t.thisDevice}</span>{/if}</span>
          {#if !a.este && p.administradores.length > 1}
            {#if p.administro}
              <button class="btn btn-ghost" disabled={busy} onclick={() => act(() => familyRemove(a.chave, null))}>
                {t.actions.requestRemoval}
              </button>
            {/if}
            <button class="btn btn-ghost" disabled={busy}
              onclick={() => withRoot(a.nome, (r) => familyRemove(a.chave, r))}>{t.actions.removeNow}</button>
          {/if}
        </div>
      {/each}
      {#if p.reserva.length > 0}
        <div class="card-meta text-muted" style="margin-top: var(--space-3)">{t.standby}</div>
        {#each p.reserva as a (a.chave)}
          <div class="row" style="margin-top: var(--space-2)">
            <span class="grow truncate">{a.nome} <code class="text-muted">{a.chave.slice(0, 8)}</code></span>
            <button class="btn btn-ghost" disabled={busy}
              onclick={() => withRoot(a.nome, (r) => familyRemove(a.chave, r))}>{t.actions.removeNow}</button>
          </div>
        {/each}
      {/if}
      {#if !p.administro}
        <button class="btn btn-secondary" style="margin-top: var(--space-3)" disabled={busy}
          onclick={() => withRoot(t.actions.appointThis, (r) => familyAppointThis(r))}>{t.actions.appointThis}</button>
      {/if}
    </div>

    {#if p.pedidos.length > 0}
      <div class="card elev-sm">
        <div class="card-title">{t.requests}</div>
        <div class="card-meta text-muted">{t.onlyRootRemoves}</div>
        {#each p.pedidos as x (x.id)}
          <div class="row" style="margin-top: var(--space-2); flex-wrap: wrap">
            <span class="grow">
              {t.request(x.autor, x.nome)}:
              <span class="text-muted">{x.cancelado ? t.cancelled : x.nao_se_aplica ? t.noLongerApplies : x.falta_horas !== null ? t.hoursLeft(x.falta_horas) : t.alreadyValid}</span>
            </span>
            {#if x.contra_mim}
              <button class="btn btn-primary" disabled={busy} onclick={() => act(() => familyCancel(null, null))}>
                {t.actions.cancel}
              </button>
            {:else if !x.cancelado && !x.nao_se_aplica}
              <button class="btn btn-ghost" disabled={busy}
                onclick={() => withRoot(x.nome, (r) => familyCancel(x.visado, r))}>{t.actions.cancelWithRoot}</button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    <div class="card elev-sm">
      <div class="card-title">{t.members}</div>
      {#each p.membros as m (m.impressao)}
        <div class="row" style="margin-top: var(--space-2)">
          <span class="grow truncate">{m.nome}
            {#if m.este}<span class="tag tag-outline">{t.thisDevice}</span>{/if}
            {#if m.administra}<span class="tag tag-outline">{t.administers(m.administra)}</span>{/if}</span>
          {#if p.administro && !m.este}
            <button class="btn {revoking === m.impressao ? 'btn-primary' : 'btn-ghost'}" disabled={busy}
              onclick={() => revoke(m.impressao)}>
              {revoking === m.impressao ? t.actions.revokeConfirm(m.nome) : t.actions.revoke}
            </button>
          {/if}
        </div>
        {#if revoking === m.impressao}
          <div class="card-meta text-muted">
            {m.administra ? t.actions.revokeAdmin(m.administra) : t.actions.revokeNote}
          </div>
        {/if}
      {/each}
      {#if p.membros_total > p.membros.length}
        <div class="card-meta text-muted">{t.membersCut(p.membros.length, p.membros_total)}</div>
        {#if p.administro}
          <label class="card-meta text-muted" for="revoke-name">{t.revokeByName}</label>
          <div class="row">
            <input id="revoke-name" class="input grow" autocomplete="off" spellcheck="false"
              bind:value={nameToRevoke} />
            <button class="btn {revoking === `nome:${nameToRevoke.trim()}` ? 'btn-primary' : 'btn-ghost'}"
              disabled={busy || !nameToRevoke.trim()} onclick={revokeByName}>
              {revoking === `nome:${nameToRevoke.trim()}` ? t.actions.revokeConfirm(nameToRevoke.trim()) : t.actions.revoke}
            </button>
          </div>
        {/if}
      {/if}
      {#each p.revogados.filter((r) => r.administra) as r (r.impressao)}
        <div class="card-meta text-muted">{t.revokedAdministers(r.nome, r.administra ?? "")}</div>
      {/each}
      {#if p.revogados.length > 0}
        <div class="card-meta text-muted" style="margin-top: var(--space-3)">
          {t.revoked}: {p.revogados.map((r) => r.nome).join(", ")}
          {#if p.revogados_total > p.revogados.length}{t.revokedCut(p.revogados_total - p.revogados.length)}{/if}
        </div>
      {/if}
    </div>

    {#if p.administro}
      <div class="card elev-sm">
        <div class="card-title">{t.enroll.title}</div>
        {#if enrolling}
          <p class="text-muted">{t.enroll.compare(enrolling.name)}</p>
          <div class="safety-number">{enrolling.number}</div>
          <div class="row" style="margin-top: var(--space-3)">
            <span class="grow"></span>
            <button class="btn btn-ghost" onclick={() => (enrolling = null)}>{t.giveUp}</button>
            <button class="btn btn-primary" disabled={busy} onclick={enroll}>{t.enroll.equal}</button>
          </div>
        {:else}
          <p class="card-meta text-muted">{t.enroll.body}</p>
          {#each neighbors as v (v.endereco)}
            <div class="row" style="margin-top: var(--space-2)">
              <span class="grow truncate">{v.nome}</span>
              <button class="btn btn-ghost" disabled={busy} onclick={() => checkWhoIs(v)}>{t.enroll.title}</button>
            </div>
          {:else}
            <p class="card-meta text-muted">{t.enroll.none}</p>
          {/each}
        {/if}
      </div>
    {/if}

    <div class="card elev-sm">
      <div class="card-title">{t.logTitle}</div>
      {#if p.registo_total > p.registo.length}
        <div class="card-meta text-muted">{t.logCut(p.registo.length, p.registo_total)}</div>
      {/if}
      {#each p.registo as l, i (i)}
        <div class="card-meta" style="margin-top: var(--space-1)">
          <span class="text-muted">{dateOf(l.quando)}</span> {sentence(l, t.log)}
        </div>
      {/each}
    </div>
  </div>
{/if}

<style>
  .groups {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(7.5em, 1fr));
    gap: var(--space-2);
    list-style: none;
    padding: 0;
    margin: var(--space-3) 0 0;
  }
  .groups code {
    font-size: 1.1em;
    letter-spacing: 0.05em;
  }
</style>
