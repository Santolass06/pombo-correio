<script lang="ts">
  // A aba Família: criar, ver e administrar. A lógica está no Rust
  // (`rede::painel`); aqui só se mostra e se pergunta.
  import { onMount } from "svelte";
  import {
    familiaAbrirFicheiro,
    familiaAceitarConvite,
    familiaAvaliar,
    familiaCancelar,
    familiaComecar,
    familiaConfirmar,
    familiaCriar,
    familiaDesistir,
    familiaInscrever,
    familiaNomearEste,
    familiaQuemE,
    familiaRecusarConvite,
    familiaReparar,
    familiaRetirar,
    familiaRevogar,
    familiaRevogarNome,
    familiaSair,
    familiaSugerir,
    familiaValidade,
    familiaVista,
    type Raiz,
    type VistaDaFamilia,
    type Vizinho,
  } from "./api";
  import { data, frase } from "./familia";
  import { textos } from "./textos";

  let {
    aoMudar,
    vizinhos = [],
    recarregar = 0,
  }: { aoMudar: (v: VistaDaFamilia) => void; vizinhos?: Vizinho[]; recarregar?: number } = $props();

  const t = textos.familia;
  const VALIDADES = [30, 90, 365, null] as const;

  let vista = $state<VistaDaFamilia | null>(null);
  let erro = $state("");
  let aviso = $state("");
  let ocupado = $state(false);

  // Criar: inicio → codigo → confirmar → ficheiro.
  let passo = $state<"inicio" | "codigo" | "confirmar" | "ficheiro">("inicio");
  let grupos = $state<string[]>([]);
  let pedir = $state<[number, number]>([1, 2]);
  let escritos = $state<[string, string]>(["", ""]);
  let comFicheiro = $state(false);
  let sugerida = $state("");
  let palavraPasse = $state("");
  let repetida = $state("");
  let fraca = $state<string | null>(null);

  // Um ato que pede a raiz fica à espera dela aqui.
  let pedeRaiz = $state<{ titulo: string; fazer: (r: Raiz) => Promise<VistaDaFamilia> } | null>(null);
  let origem = $state<"papel" | "ficheiro">("papel");
  let codigoDaRaiz = $state("");
  let ficheiroPronto = $state(false);
  let palavraDoFicheiro = $state("");

  /** A impressão digital do membro a revogar, depois do primeiro toque. */
  let aRevogar = $state<string | null>(null);
  /** Revogar pelo nome, quando o painel mostra só parte dos membros. */
  let nomeARevogar = $state("");
  /** O primeiro toque em «Sair» arma; o segundo, logo a seguir, sai. */
  let aSair = $state(false);

  /** Inscrever: o aparelho escolhido e o número que mostrou. */
  let aInscrever = $state<{ destino: Vizinho; nome: string; numero: string } | null>(null);

  // Chegou um convite com a aba aberta.
  $effect(() => {
    if (recarregar > 0) atualizar();
  });

  const verQuemE = (destino: Vizinho) =>
    correr(async () => {
      const q = await familiaQuemE(destino);
      aInscrever = { destino, nome: q.nome, numero: q.numero_seguranca };
    });

  const inscrever = () =>
    correr(async () => {
      if (!aInscrever) return;
      const { destino, nome, numero } = aInscrever;
      mostrar(await familiaInscrever(destino, numero));
      aInscrever = null;
      aviso = t.inscrever.convidado(nome);
    });

  onMount(() => {
    atualizar();
    // Sair da aba larga o que estava a meio: a raiz não fica em memória à toa.
    return () => void familiaDesistir();
  });

  function mostrar(v: VistaDaFamilia) {
    vista = v;
    aoMudar(v);
  }

  async function atualizar() {
    try {
      mostrar(await familiaVista());
    } catch (e) {
      erro = String(e);
    }
  }

  /** Corre uma ação, com o botão desligado e o erro à vista. Qualquer ação
   * desarma o «Revogar» que estivesse à espera do segundo toque. */
  async function correr(f: () => Promise<void>) {
    erro = "";
    aRevogar = null;
    ocupado = true;
    try {
      await f();
    } catch (e) {
      erro = String(e);
    } finally {
      ocupado = false;
    }
  }

  const comecar = () =>
    correr(async () => {
      const c = await familiaComecar();
      grupos = c.grupos;
      pedir = c.pedir;
      escritos = ["", ""];
      passo = "codigo";
    });

  const confirmar = () =>
    correr(async () => {
      await familiaConfirmar(escritos);
      // O código já não precisa de estar no ecrã.
      grupos = [];
      sugerida = await familiaSugerir();
      passo = "ficheiro";
    });

  async function avaliar() {
    fraca = palavraPasse ? await familiaAvaliar(palavraPasse) : null;
  }

  const criar = () =>
    correr(async () => {
      const r = await familiaCriar(comFicheiro ? palavraPasse || sugerida : null);
      if (!r) return; // desistiu do seletor: tudo igual, pode tentar de novo
      limparCriacao();
      if (r.aviso) aviso = r.aviso;
      mostrar(r.vista);
    });

  function limparCriacao() {
    passo = "inicio";
    grupos = [];
    escritos = ["", ""];
    comFicheiro = false;
    sugerida = palavraPasse = repetida = "";
    fraca = null;
  }

  async function desistir() {
    limparCriacao();
    await familiaDesistir();
  }

  const palavraEscolhida = $derived(palavraPasse || sugerida);
  const podeCriar = $derived(
    !comFicheiro || (palavraPasse === "" ? repetida === sugerida : repetida === palavraPasse && !fraca),
  );

  // --- A raiz ---

  function comRaiz(titulo: string, fazer: (r: Raiz) => Promise<VistaDaFamilia>) {
    pedeRaiz = { titulo, fazer };
    origem = "papel";
    codigoDaRaiz = palavraDoFicheiro = "";
    ficheiroPronto = false;
  }

  const escolherFicheiro = () =>
    correr(async () => {
      ficheiroPronto = await familiaAbrirFicheiro();
    });

  const usarRaiz = () =>
    correr(async () => {
      if (!pedeRaiz) return;
      const raiz: Raiz =
        origem === "papel"
          ? { tipo: "papel", codigo: codigoDaRaiz }
          : { tipo: "ficheiro", palavra_passe: palavraDoFicheiro };
      mostrar(await pedeRaiz.fazer(raiz));
      fecharRaiz();
    });

  function fecharRaiz() {
    pedeRaiz = null;
    codigoDaRaiz = palavraDoFicheiro = "";
    ficheiroPronto = false;
    void familiaDesistir();
  }

  const agir = (f: () => Promise<VistaDaFamilia>) =>
    correr(async () => {
      mostrar(await f());
    });

  let desarmar: ReturnType<typeof setTimeout> | undefined;

  function revogar(impressao: string) {
    if (aRevogar !== impressao) {
      aRevogar = impressao;
      // O segundo toque tem de vir logo: armado para sempre, um clique
      // distraído mais tarde revogava sem aviso.
      clearTimeout(desarmar);
      desarmar = setTimeout(() => (aRevogar = null), 8000);
      return;
    }
    agir(() => familiaRevogar(impressao));
  }

  function revogarPorNome() {
    const nome = nomeARevogar.trim();
    if (aRevogar !== `nome:${nome}`) {
      aRevogar = `nome:${nome}`;
      clearTimeout(desarmar);
      desarmar = setTimeout(() => (aRevogar = null), 8000);
      return;
    }
    nomeARevogar = "";
    agir(() => familiaRevogarNome(nome));
  }

  function sair() {
    if (!aSair) {
      aSair = true;
      clearTimeout(desarmar);
      desarmar = setTimeout(() => (aSair = false), 8000);
      return;
    }
    aSair = false;
    agir(familiaSair);
  }

  const reparar = () =>
    correr(async () => {
      const [v, copia] = await familiaReparar();
      mostrar(v);
      aviso = t.reparado(copia);
    });
</script>

{#if vista?.problema}
  <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
    <strong>{t.problema}</strong>
    <div class="card-meta text-muted">{vista.problema}</div>
    {#if vista.painel}
      <button class="btn btn-secondary" style="margin-top: var(--space-3)" disabled={ocupado} onclick={reparar}>
        {t.reparar}
      </button>
    {/if}
  </div>
{/if}

{#if erro}
  <div class="card elev-sm linha" role="alert" style="margin-bottom: var(--space-4)">
    <span class="cresce">{erro}</span>
    <button class="btn btn-ghost" onclick={() => (erro = "")}>Fechar</button>
  </div>
{/if}

{#if aviso}
  <div class="card elev-sm linha" role="alert" style="margin-bottom: var(--space-4)">
    <span class="cresce">{aviso}</span>
    <button class="btn btn-ghost" onclick={() => (aviso = "")}>Fechar</button>
  </div>
{/if}

{#if pedeRaiz}
  <div class="card elev-sm" style="margin-bottom: var(--space-4)">
    <div class="card-title">{t.raiz.titulo}: {pedeRaiz.titulo}</div>
    <div class="linha" style="margin: var(--space-3) 0">
      <button class="btn {origem === 'papel' ? 'btn-secondary' : 'btn-ghost'}" onclick={() => (origem = "papel")}>
        {t.raiz.papel}
      </button>
      <button class="btn {origem === 'ficheiro' ? 'btn-secondary' : 'btn-ghost'}" onclick={() => (origem = "ficheiro")}>
        {t.raiz.ficheiro}
      </button>
    </div>
    {#if origem === "papel"}
      <label class="card-meta text-muted" for="codigo-raiz">{t.raiz.codigo}</label>
      <textarea
        id="codigo-raiz" class="input" autocomplete="off" spellcheck="false" autocapitalize="characters"
        bind:value={codigoDaRaiz}></textarea>
    {:else}
      <button class="btn btn-secondary" onclick={escolherFicheiro} disabled={ocupado}>{t.raiz.escolher}</button>
      {#if ficheiroPronto}
        <p class="card-meta text-muted">{t.raiz.escolhido}</p>
        <label class="card-meta text-muted" for="palavra-ficheiro">{t.raiz.palavraPasse}</label>
        <input id="palavra-ficheiro" class="input" type="password" autocomplete="off" bind:value={palavraDoFicheiro} />
      {/if}
    {/if}
    <div class="linha" style="margin-top: var(--space-3)">
      <span class="cresce card-meta text-muted">{ocupado && origem === "ficheiro" ? t.raiz.aAbrir : ""}</span>
      <button class="btn btn-ghost" onclick={fecharRaiz}>{t.desistir}</button>
      <button
        class="btn btn-primary" onclick={usarRaiz}
        disabled={ocupado || (origem === "papel" ? !codigoDaRaiz.trim() : !ficheiroPronto || !palavraDoFicheiro)}>
        {t.raiz.continuar}
      </button>
    </div>
  </div>
{/if}

{#if vista && !vista.painel}
  {#each vista.convites as c (c.impressao)}
    <div class="card elev-sm" style="margin-bottom: var(--space-4)">
      <div class="card-title">{t.convite.titulo(c.nome)}</div>
      <p class="text-muted">{t.convite.de(c.administrador, c.familia, data(c.atualizada))}</p>
      <p class="text-muted">{t.convite.corpo}</p>
      <div class="numero-seguranca">{c.numero_seguranca}</div>
      <div class="linha" style="margin-top: var(--space-3)">
        <span class="cresce"></span>
        <button class="btn btn-ghost" disabled={ocupado}
          onclick={() => agir(() => familiaRecusarConvite(c.impressao))}>{t.convite.recusar}</button>
        <button class="btn btn-primary" disabled={ocupado}
          onclick={() => agir(() => familiaAceitarConvite(c.impressao))}>{t.convite.aceitar}</button>
      </div>
    </div>
  {/each}
  {#if passo === "inicio"}
    <div class="card elev-sm vazio">
      <h3>{t.semFamilia.titulo}</h3>
      <p class="text-muted">{t.semFamilia.corpo}</p>
      <button class="btn btn-primary" onclick={comecar} disabled={ocupado || !!vista.problema}>
        {t.semFamilia.criar}
      </button>
    </div>
  {:else if passo === "codigo"}
    <div class="card elev-sm">
      <div class="card-title">{t.codigo.titulo}</div>
      <p class="text-muted">{t.codigo.corpo}</p>
      <ol class="grupos">
        {#each grupos as g, i (i)}
          <li><span class="text-muted">{i + 1}</span> <code>{g}</code></li>
        {/each}
      </ol>
      <div class="linha" style="margin-top: var(--space-3)">
        <span class="cresce"></span>
        <button class="btn btn-ghost" onclick={desistir}>{t.desistir}</button>
        <button class="btn btn-primary" onclick={() => (passo = "confirmar")}>{t.codigo.escrito}</button>
      </div>
    </div>
  {:else if passo === "confirmar"}
    <div class="card elev-sm">
      <div class="card-title">{t.confirmar.titulo}</div>
      {#each pedir as n, i (n)}
        <label class="card-meta text-muted" for="grupo-{i}">{t.confirmar.grupo(n)}</label>
        <input
          id="grupo-{i}" class="input" autocomplete="off" spellcheck="false" autocapitalize="characters"
          maxlength="7" bind:value={escritos[i]} />
      {/each}
      <div class="linha" style="margin-top: var(--space-3)">
        <span class="cresce"></span>
        <button class="btn btn-ghost" onclick={desistir}>{t.desistir}</button>
        <button class="btn btn-primary" onclick={confirmar} disabled={ocupado || !escritos[0] || !escritos[1]}>
          {t.confirmar.botao}
        </button>
      </div>
    </div>
  {:else}
    <div class="card elev-sm">
      <div class="card-title">{t.ficheiro.titulo}</div>
      <p class="text-muted">{t.ficheiro.corpo}</p>
      <label class="linha"><input type="checkbox" bind:checked={comFicheiro} /> {t.ficheiro.quero}</label>
      {#if comFicheiro}
        <p class="card-meta text-muted">{t.ficheiro.sugerida}</p>
        <div class="numero-seguranca">{sugerida}</div>
        <label class="card-meta text-muted" for="palavra">{t.ficheiro.palavraPasse}</label>
        <input
          id="palavra" class="input" type="password" autocomplete="new-password" placeholder={sugerida}
          bind:value={palavraPasse} oninput={avaliar} />
        {#if fraca}<p class="card-meta text-muted">{fraca}</p>{/if}
        <label class="card-meta text-muted" for="repetida">{t.ficheiro.repetir}</label>
        <input id="repetida" class="input" type="password" autocomplete="new-password" bind:value={repetida} />
        {#if repetida && repetida !== palavraEscolhida}<p class="card-meta text-muted">{t.ficheiro.diferentes}</p>{/if}
      {/if}
      <div class="linha" style="margin-top: var(--space-3)">
        <span class="cresce"></span>
        <button class="btn btn-ghost" onclick={desistir}>{t.desistir}</button>
        <button class="btn btn-primary" onclick={criar} disabled={ocupado || !podeCriar}>
          {ocupado ? t.ficheiro.aCriar : t.ficheiro.criar}
        </button>
      </div>
    </div>
  {/if}
{:else if vista?.painel}
  {@const p = vista.painel}
  <div class="lista">
    <div class="card elev-sm">
      <div class="card-title">{t.aba} {p.familia}</div>
      {#if p.expirada}
        <div class="card-meta" role="alert"><strong>{t.validade.expirada}</strong></div>
      {:else}
        <div class="card-meta text-muted">
          {p.resta_dias === null ? t.validade.nuncaExpira : t.validade.resta(p.resta_dias)}
        </div>
      {/if}
      {#if p.validade === null}<div class="card-meta text-muted">{t.validade.nuncaAviso}</div>{/if}
      {#if p.desconhecida}
        <div class="card-meta" role="alert"><strong>{t.desconhecida}</strong></div>
        {#if !p.administro}
          <div class="linha" style="margin-top: var(--space-2)">
            <span class="cresce"></span>
            <button class="btn {aSair ? 'btn-primary' : 'btn-ghost'}" disabled={ocupado} onclick={sair}>
              {aSair ? t.sairConfirma : t.sair}
            </button>
          </div>
        {/if}
      {/if}
      <div class="card-meta text-muted">{t.outros}</div>
      {#if p.administro}
        <div class="linha" style="margin-top: var(--space-3); flex-wrap: wrap">
          <span class="card-meta text-muted cresce">{t.validade.titulo}</span>
          {#each VALIDADES as d (d)}
            <button
              class="btn {p.validade === d ? 'btn-secondary' : 'btn-ghost'}"
              disabled={ocupado || p.validade === d} onclick={() => agir(() => familiaValidade(d))}>
              {t.validade.opcao(d)}
            </button>
          {/each}
        </div>
      {/if}
    </div>

    <div class="card elev-sm">
      <div class="card-title">{t.administradores}</div>
      {#each p.administradores as a (a.chave)}
        <div class="linha" style="margin-top: var(--space-2); flex-wrap: wrap">
          <span class="cresce trunca">{a.nome} <code class="text-muted">{a.chave.slice(0, 8)}</code>
            {#if a.este}<span class="tag tag-outline">{t.esteAparelho}</span>{/if}</span>
          {#if !a.este && p.administradores.length > 1}
            {#if p.administro}
              <button class="btn btn-ghost" disabled={ocupado} onclick={() => agir(() => familiaRetirar(a.chave, null))}>
                {t.acoes.pedirRetirada}
              </button>
            {/if}
            <button class="btn btn-ghost" disabled={ocupado}
              onclick={() => comRaiz(a.nome, (r) => familiaRetirar(a.chave, r))}>{t.acoes.retirarJa}</button>
          {/if}
        </div>
      {/each}
      {#if p.reserva.length > 0}
        <div class="card-meta text-muted" style="margin-top: var(--space-3)">{t.reserva}</div>
        {#each p.reserva as a (a.chave)}
          <div class="linha" style="margin-top: var(--space-2)">
            <span class="cresce trunca">{a.nome} <code class="text-muted">{a.chave.slice(0, 8)}</code></span>
            <button class="btn btn-ghost" disabled={ocupado}
              onclick={() => comRaiz(a.nome, (r) => familiaRetirar(a.chave, r))}>{t.acoes.retirarJa}</button>
          </div>
        {/each}
      {/if}
      {#if !p.administro}
        <button class="btn btn-secondary" style="margin-top: var(--space-3)" disabled={ocupado}
          onclick={() => comRaiz(t.acoes.nomearEste, (r) => familiaNomearEste(r))}>{t.acoes.nomearEste}</button>
      {/if}
    </div>

    {#if p.pedidos.length > 0}
      <div class="card elev-sm">
        <div class="card-title">{t.pedidos}</div>
        <div class="card-meta text-muted">{t.soARaizTira}</div>
        {#each p.pedidos as x (x.id)}
          <div class="linha" style="margin-top: var(--space-2); flex-wrap: wrap">
            <span class="cresce">
              {t.pedido(x.autor, x.nome)}:
              <span class="text-muted">{x.cancelado ? t.cancelado : x.nao_se_aplica ? t.naoSeAplica : x.falta_horas !== null ? t.faltam(x.falta_horas) : t.jaVale}</span>
            </span>
            {#if x.contra_mim}
              <button class="btn btn-primary" disabled={ocupado} onclick={() => agir(() => familiaCancelar(null, null))}>
                {t.acoes.cancelar}
              </button>
            {:else if !x.cancelado && !x.nao_se_aplica}
              <button class="btn btn-ghost" disabled={ocupado}
                onclick={() => comRaiz(x.nome, (r) => familiaCancelar(x.visado, r))}>{t.acoes.cancelarComRaiz}</button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    <div class="card elev-sm">
      <div class="card-title">{t.membros}</div>
      {#each p.membros as m (m.impressao)}
        <div class="linha" style="margin-top: var(--space-2)">
          <span class="cresce trunca">{m.nome}
            {#if m.este}<span class="tag tag-outline">{t.esteAparelho}</span>{/if}
            {#if m.administra}<span class="tag tag-outline">{t.administra(m.administra)}</span>{/if}</span>
          {#if p.administro && !m.este}
            <button class="btn {aRevogar === m.impressao ? 'btn-primary' : 'btn-ghost'}" disabled={ocupado}
              onclick={() => revogar(m.impressao)}>
              {aRevogar === m.impressao ? t.acoes.revogarConfirma(m.nome) : t.acoes.revogar}
            </button>
          {/if}
        </div>
        {#if aRevogar === m.impressao}
          <div class="card-meta text-muted">
            {m.administra ? t.acoes.revogarAdmin(m.administra) : t.acoes.revogarNota}
          </div>
        {/if}
      {/each}
      {#if p.membros_total > p.membros.length}
        <div class="card-meta text-muted">{t.membrosCortados(p.membros.length, p.membros_total)}</div>
        {#if p.administro}
          <label class="card-meta text-muted" for="revogar-nome">{t.revogarPorNome}</label>
          <div class="linha">
            <input id="revogar-nome" class="input cresce" autocomplete="off" spellcheck="false"
              bind:value={nomeARevogar} />
            <button class="btn {aRevogar === `nome:${nomeARevogar.trim()}` ? 'btn-primary' : 'btn-ghost'}"
              disabled={ocupado || !nomeARevogar.trim()} onclick={revogarPorNome}>
              {aRevogar === `nome:${nomeARevogar.trim()}` ? t.acoes.revogarConfirma(nomeARevogar.trim()) : t.acoes.revogar}
            </button>
          </div>
        {/if}
      {/if}
      {#each p.revogados.filter((r) => r.administra) as r (r.impressao)}
        <div class="card-meta text-muted">{t.revogadoAdministra(r.nome, r.administra ?? "")}</div>
      {/each}
      {#if p.revogados.length > 0}
        <div class="card-meta text-muted" style="margin-top: var(--space-3)">
          {t.revogados}: {p.revogados.map((r) => r.nome).join(", ")}
          {#if p.revogados_total > p.revogados.length}{t.revogadosCortados(p.revogados_total - p.revogados.length)}{/if}
        </div>
      {/if}
    </div>

    {#if p.administro}
      <div class="card elev-sm">
        <div class="card-title">{t.inscrever.titulo}</div>
        {#if aInscrever}
          <p class="text-muted">{t.inscrever.comparar(aInscrever.nome)}</p>
          <div class="numero-seguranca">{aInscrever.numero}</div>
          <div class="linha" style="margin-top: var(--space-3)">
            <span class="cresce"></span>
            <button class="btn btn-ghost" onclick={() => (aInscrever = null)}>{t.desistir}</button>
            <button class="btn btn-primary" disabled={ocupado} onclick={inscrever}>{t.inscrever.igual}</button>
          </div>
        {:else}
          <p class="card-meta text-muted">{t.inscrever.corpo}</p>
          {#each vizinhos as v (v.endereco)}
            <div class="linha" style="margin-top: var(--space-2)">
              <span class="cresce trunca">{v.nome}</span>
              <button class="btn btn-ghost" disabled={ocupado} onclick={() => verQuemE(v)}>{t.inscrever.titulo}</button>
            </div>
          {:else}
            <p class="card-meta text-muted">{t.inscrever.nenhum}</p>
          {/each}
        {/if}
      </div>
    {/if}

    <div class="card elev-sm">
      <div class="card-title">{t.registoTitulo}</div>
      {#if p.registo_total > p.registo.length}
        <div class="card-meta text-muted">{t.registoCortado(p.registo.length, p.registo_total)}</div>
      {/if}
      {#each p.registo as l, i (i)}
        <div class="card-meta" style="margin-top: var(--space-1)">
          <span class="text-muted">{data(l.quando)}</span> {frase(l, t.registo)}
        </div>
      {/each}
    </div>
  </div>
{/if}

<style>
  .grupos {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(7.5em, 1fr));
    gap: var(--space-2);
    list-style: none;
    padding: 0;
    margin: var(--space-3) 0 0;
  }
  .grupos code {
    font-size: 1.1em;
    letter-spacing: 0.05em;
  }
</style>
