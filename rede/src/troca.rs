//! Convites para a família e troca de listas entre membros.
//!
//! O desenho está no PLANO («Inscrição, troca de listas e renovação»). A lista
//! vale por si (cada ato é assinado); a assinatura da entrega diz **quem** a
//! entrega, e só se responde ou junta o que vem de um membro não revogado —
//! senão um revogado pedia listas frescas, tirava-lhes a revogação e
//! renovava quem ainda não a conhece.

use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    familia::{Lista, Transporte, Pertenca, Rigor},
    identity::{Identity, PublicIdentity},
};

use crate::{
    familia::Familia,
    protocolo::{ListaCifrada, ListaEntregue, Proposito, Recusa, Recusado},
};

/// Maior corpo aceite num convite ou numa troca: a lista (até 16 MiB), selada
/// e em hexadecimal, e um pouco mais.
pub(crate) const LIMITE_DA_ENTREGA: usize = 34 << 20;

fn ler_lista(entregue: &ListaEntregue) -> Option<Lista> {
    let t: Transporte = serde_json::from_str(&entregue.lista).ok()?;
    // Dos atos, os que valerem: um estragado não estraga a troca toda.
    Lista::importar(t, Rigor::OQueValer).ok()
}

fn exportar(lista: &Lista) -> Result<String> {
    Ok(serde_json::to_string(&lista.exportar())?)
}

/// Um convite que chegou e se conferiu: falta a pessoa aceitar.
#[derive(Debug, Clone)]
pub struct Convite {
    /// Quem convida (o aparelho; o número dele é o que se compara).
    pub de: PublicIdentity,
    /// O nome, na lista, da chave de administração que assinou o convite.
    pub administrador: String,
    pub lista: Lista,
}

impl Convite {
    /// O início da raiz, como o painel o mostra.
    pub fn familia(&self) -> String {
        hex::encode(&self.lista.raiz()[..8])
    }

    /// O `quando` do ato mais recente: uma data velha pode ser uma cópia de
    /// antes (de um administrador já retirado, que não se apanha offline).
    /// Limitado como as datas do painel: vem assinado por outros.
    pub fn atualizada(&self) -> u64 {
        self.lista.mais_recente().min(crate::painel::MAIOR_QUANDO)
    }
}

/// Confere um convite que chegou a `eu`. Não muda nada: aceitar é da pessoa.
///
/// O convite tem de vir assinado pela identidade de quem o entrega **e** por
/// uma chave de administração em funções na lista que traz; quem entrega tem
/// de ser membro nessa lista e, se a nomeação diz o aparelho da chave, esse
/// aparelho. Uma cópia de antes de uma retirada não se apanha aqui (ver
/// «Revisão de `arrumacoes`» no PLANO).
pub(crate) fn conferir_convite(
    eu: &PublicIdentity,
    familia: &Familia,
    entregue: &ListaEntregue,
) -> Result<Convite, Recusa> {
    let chave = entregue
        .chave_de_quem_convida(eu)
        .ok_or(Recusa::AssinaturaInvalida)?;
    if familia.lista().is_some() || familia.problema().is_some() {
        return Err(Recusa::JaEmFamilia);
    }
    let lista = ler_lista(entregue).ok_or(Recusa::AssinaturaInvalida)?;
    let nenhum = Default::default();
    let Some(administrador) = lista.administradores(&nenhum).remove(&chave) else {
        return Err(Recusa::AssinaturaInvalida);
    };
    let membro = |quem: &PublicIdentity| matches!(lista.pertenca(&quem.fingerprint(), &nenhum), Pertenca::Membro { .. });
    if !membro(eu) || !membro(&entregue.de) {
        return Err(Recusa::AssinaturaInvalida);
    }
    // Uma chave guardada num aparelho, usada por outro, não convida.
    if lista.aparelho_de(&chave).is_some_and(|aparelho| aparelho != entregue.de.fingerprint()) {
        return Err(Recusa::AssinaturaInvalida);
    }
    Ok(Convite {
        de: entregue.de.clone(),
        administrador: crate::mostravel(&administrador),
        lista,
    })
}

/// Atende uma troca: junta a lista que chegou e devolve a deste aparelho. `None`
/// quando não há nada a trocar (sem família, de outra, ou de quem não é
/// membro): responde-se sem lista, e não se junta nada.
///
/// Quem não é membro aqui passa a sê-lo se a lista dele, junta à deste
/// aparelho, o fizer membro: é o convite cujo «sim» (o 202) se perdeu. A
/// vista é a deste aparelho depois da união, por isso uma cópia velha não
/// desfaz uma revogação nem dá poder a uma chave retirada.
pub(crate) fn atender_troca(eu: &Identity, familia: &Familia, entregue: &ListaEntregue) -> Result<Option<ListaEntregue>, Recusa> {
    if !entregue.confere(Proposito::Troca, &eu.public()) {
        return Err(Recusa::AssinaturaInvalida);
    }
    let Some(minha) = familia.lista() else { return Ok(None) };
    let Some(deles) = ler_lista(entregue) else { return Ok(None) };
    if deles.raiz() != minha.raiz() {
        return Ok(None);
    }
    let cumpridos = familia.cumpridos();
    match minha.pertenca(&entregue.de.fingerprint(), &cumpridos) {
        Pertenca::Membro { .. } => {}
        Pertenca::Revogado => return Err(Recusa::Revogado),
        Pertenca::Fora => {
            let mut junta = minha.clone();
            if junta.juntar(&deles).is_err()
                || !matches!(junta.pertenca(&entregue.de.fingerprint(), &cumpridos), Pertenca::Membro { .. })
            {
                return Ok(None);
            }
        }
    }
    // Gravar pode falhar (um `familia.json` com problema): a resposta segue
    // na mesma, que é o que o outro lado precisa.
    let _ = familia.juntar(&deles);
    let minha = familia.lista().unwrap_or(minha);
    let lista = exportar(&minha).map_err(|_| Recusa::Interno)?;
    Ok(Some(ListaEntregue::assinar(eu, Proposito::Troca, lista, &entregue.de)))
}

fn cliente_com(prazo: Duration) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(prazo)
        .build()?)
}

fn cliente() -> Result<reqwest::Client> {
    cliente_com(Duration::from_secs(30))
}

/// A troca vem depois de uma transferência que já acabou, e não pode prender
/// quem a fez (o terminal só sai depois dela): 5 s sem receber nada desiste.
/// Uma lista grande (até 16 MiB) a correr pode levar mais, até 60 s.
fn cliente_da_troca() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .build()?)
}

async fn recusa_de(resposta: reqwest::Response) -> Option<Recusa> {
    resposta.json::<Recusado>().await.ok().map(|r| r.codigo)
}

/// A identidade de quem está em `endereco`, para comparar o número antes de
/// o convidar.
pub async fn identidade_em(endereco: SocketAddr) -> Result<PublicIdentity> {
    cliente_com(Duration::from_secs(10))?
        .get(format!("http://{endereco}/identidade"))
        .send()
        .await
        .context("não consegui falar com esse aparelho")?
        .json()
        .await
        .context("esse aparelho não respondeu como um Pombo-Correio")
}

/// Como acabou um convite.
#[derive(Debug, PartialEq, Eq)]
pub enum Convidado {
    /// Entregue: falta aceitar no outro aparelho.
    Entregue,
    /// O outro aparelho já está numa família.
    JaEmFamilia,
}

/// Inscreve `destino` (se ainda não estiver) com a chave de administração
/// deste aparelho e manda-lhe o convite, em `endereco`. Quem chama já
/// comparou o número de segurança de `destino` com o que ele mostra.
pub async fn convidar(
    eu: &Identity,
    familia: &Arc<Familia>,
    caminho_admin: &Path,
    endereco: SocketAddr,
    destino: &PublicIdentity,
) -> Result<Convidado> {
    // Assinar, exportar e cifrar uma lista grande é trabalho: fora do
    // executor, que também serve as receções.
    let (f, admin, quem, eu_) = (familia.clone(), caminho_admin.to_path_buf(), destino.clone(), eu.clone());
    let (lista, inscrito, corpo) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut lista = f.lista().context("este aparelho não está em nenhuma família")?;
        let chave = f.minha_chave(&admin).context("este aparelho não tem chave de administração desta família")?;
        // A inscrição assina-se numa cópia, e só se grava com o «sim» do outro
        // lado: um aparelho que já tem família, ou que não responde, não fica
        // na lista como membro que nunca entrou.
        let mut inscrito = false;
        match lista.pertenca(&quem.fingerprint(), &f.cumpridos()) {
            Pertenca::Revogado => {
                bail!("esse aparelho foi revogado; para voltar precisa de outra identidade (reinstalar a app)")
            }
            // Reenviar um convite a quem já está inscrito não assina outra vez.
            Pertenca::Membro { .. } => {}
            Pertenca::Fora => {
                let acao = pombo_correio_core::familia::Acao::Inscrever {
                    impressao: quem.fingerprint(),
                    nome: crate::mostravel(&quem.label),
                };
                if let Some(porque) = lista.porque_nao(&chave.publica(), &acao, &f.cumpridos()) {
                    bail!("{porque}");
                }
                lista.assinar(&chave, acao, crate::familia::relogio())?;
                inscrito = true;
            }
        }
        let corpo = ListaEntregue::convite(&eu_, &chave, exportar(&lista)?, &quem).cifrar(&quem)?;
        Ok((lista, inscrito, corpo))
    })
    .await??;
    let resposta = cliente()?
        .post(format!("http://{endereco}/familia/convite"))
        .json(&corpo)
        .send()
        .await
        .context("o convite não chegou; nada mudou, e pode repetir-se")?;
    match resposta.status().as_u16() {
        200..=299 => {
            if inscrito {
                // Se não gravar, N entra na mesma, e a troca seguinte de N
                // traz a inscrição (ver `atender_troca`).
                let f = familia.clone();
                tokio::task::spawn_blocking(move || f.juntar(&lista))
                    .await?
                    .context("o convite foi entregue, mas a inscrição não se gravou aqui")?;
            }
            Ok(Convidado::Entregue)
        }
        _ => match recusa_de(resposta).await {
            Some(Recusa::JaEmFamilia) => Ok(Convidado::JaEmFamilia),
            Some(r) => bail!("{}", crate::textos::para_quem_envia(r)),
            None => bail!("o outro aparelho não aceitou o convite (versão diferente?)"),
        },
    }
}

/// Troca listas com `destino`, em `endereco` (depois de uma transferência, ou
/// na troca periódica). Devolve quantos atos novos chegaram. Antes, assina a
/// presença se for a altura. Sem família, ou se o destino não for membro,
/// não faz nada. Se o destino responder que **este** aparelho foi revogado,
/// é erro (diz-se).
pub async fn trocar(
    eu: &Identity,
    familia: &Arc<Familia>,
    caminho_admin: &Path,
    endereco: SocketAddr,
    destino: &PublicIdentity,
) -> Result<usize> {
    // A presença, a lista e a cifra: fora do executor.
    let (f, admin, quem, eu_) = (familia.clone(), caminho_admin.to_path_buf(), destino.clone(), eu.clone());
    let preparado = tokio::task::spawn_blocking(move || -> Result<Option<(Lista, ListaCifrada)>> {
        let _ = f.presenca(&admin);
        let Some(minha) = f.lista() else { return Ok(None) };
        if !matches!(minha.pertenca(&quem.fingerprint(), &f.cumpridos()), Pertenca::Membro { .. }) {
            return Ok(None);
        }
        let corpo = ListaEntregue::assinar(&eu_, Proposito::Troca, exportar(&minha)?, &quem).cifrar(&quem)?;
        Ok(Some((minha, corpo)))
    })
    .await??;
    let Some((minha, corpo)) = preparado else { return Ok(0) };
    let resposta = cliente_da_troca()?
        .post(format!("http://{endereco}/familia/troca"))
        .json(&corpo)
        .send()
        .await?;
    match resposta.status().as_u16() {
        200 => {}
        // Um membro que não reconhece este aparelho: pode ser a cópia velha
        // de um administrador retirado (o painel avisa).
        204 => {
            familia.nao_me_reconhece(destino);
            return Ok(0);
        }
        403 if recusa_de(resposta).await == Some(Recusa::Revogado) => {
            bail!("{}", crate::textos::para_quem_envia(Recusa::Revogado))
        }
        _ => return Ok(0),
    }
    let deles: ListaCifrada = resposta.json().await?;
    // Decifrar, conferir, ler (cada ato) e juntar: fora do executor.
    let (f, eu_, quem) = (familia.clone(), eu.clone(), destino.clone());
    tokio::task::spawn_blocking(move || -> Result<usize> {
        let deles = deles.abrir(&eu_).context("a resposta da troca não era para este aparelho")?;
        // A resposta tem de vir do destino a quem se enviou, e para este aparelho.
        if deles.de != quem || !deles.confere(Proposito::Troca, &eu_.public()) {
            bail!("a resposta da troca não veio do destino");
        }
        f.reconhecido();
        let Some(lista) = ler_lista(&deles) else { return Ok(0) };
        if lista.raiz() != minha.raiz() {
            return Ok(0);
        }
        f.juntar(&lista)
    })
    .await?
}

/// Quando é a primeira volta da troca periódica, depois de arrancar.
pub const PRIMEIRA_TROCA: Duration = Duration::from_secs(30);
/// De quanto em quanto tempo se troca com os membros à vista.
pub const INTERVALO_DA_TROCA: Duration = Duration::from_secs(10 * 60);

/// Quantos anúncios se consideram por volta, quantos ao mesmo tempo, quanto
/// se espera por cada identidade, e pela volta inteira (ver «Revisão de
/// `arrumacoes`» no PLANO): um anúncio mudo, ou muitos, não adiam a volta.
const MAIS_ANUNCIOS: usize = 16;
const AO_MESMO_TEMPO: usize = 4;
const PRAZO_DA_IDENTIDADE: Duration = Duration::from_secs(3);
const PRAZO_DA_VOLTA: Duration = Duration::from_secs(30);

/// Uma volta da troca periódica: procura na rede local, confere a identidade
/// de cada aparelho anunciado com a impressão do anúncio e troca com os que
/// são membros (ver «Revisão da inscrição» no PLANO). Devolve quantos atos
/// novos chegaram. Nenhuma falha pára a volta: salta-se esse aparelho.
pub async fn trocar_na_rede(eu: &Identity, familia: &Arc<Familia>, caminho_admin: &Path) -> usize {
    if familia.lista().is_none() {
        return 0;
    }
    let minha = crate::descoberta::impressao_curta(&eu.public());
    let procura = tokio::task::spawn_blocking(move || {
        crate::descoberta::procurar(Duration::from_secs(3), Some(&minha))
    });
    let Ok(Ok(vistos)) = procura.await else {
        return 0;
    };
    trocar_com_os_vistos(eu, familia, caminho_admin, vistos).await
}

/// O resto da volta, sem o mDNS. Antes de qualquer pedido, só ficam os
/// anúncios com a impressão curta de um membro (até [`MAIS_ANUNCIOS`]); depois
/// só se troca com quem apresenta a identidade que o anúncio diz.
pub async fn trocar_com_os_vistos(
    eu: &Identity,
    familia: &Arc<Familia>,
    caminho_admin: &Path,
    vistos: Vec<crate::descoberta::Descoberto>,
) -> usize {
    let Some(lista) = familia.lista() else {
        return 0;
    };
    let curta = |i: &[u8; 32]| hex::encode(i)[..16].to_string();
    let membros: std::collections::BTreeSet<String> =
        lista.membros(&familia.cumpridos()).keys().filter(|i| **i != eu.public().fingerprint()).map(curta).collect();
    let mut escolhidos = std::collections::BTreeMap::new();
    for d in vistos {
        if let Some(anunciada) = d.impressao.clone()
            && membros.contains(&anunciada)
            && escolhidos.len() < MAIS_ANUNCIOS
        {
            escolhidos.entry(anunciada).or_insert(d.endereco);
        }
    }
    let vez = Arc::new(tokio::sync::Semaphore::new(AO_MESMO_TEMPO));
    let mut tarefas = tokio::task::JoinSet::new();
    for (anunciada, endereco) in escolhidos {
        let (vez, eu, familia, admin) = (vez.clone(), eu.clone(), familia.clone(), caminho_admin.to_path_buf());
        tarefas.spawn(async move {
            let _vez = vez.acquire_owned().await.ok()?;
            let quem = tokio::time::timeout(PRAZO_DA_IDENTIDADE, identidade_em(endereco)).await.ok()?.ok()?;
            if crate::descoberta::impressao_curta(&quem) != anunciada {
                return None;
            }
            trocar(&eu, &familia, &admin, endereco, &quem).await.ok()
        });
    }
    let mut novos = 0;
    // O que não acabar no prazo da volta larga-se (o `JoinSet` aborta-o).
    let _ = tokio::time::timeout(PRAZO_DA_VOLTA, async {
        while let Some(feito) = tarefas.join_next().await {
            novos += feito.ok().flatten().unwrap_or(0);
        }
    })
    .await;
    novos
}

/// A troca periódica, para sempre: a primeira volta [`PRIMEIRA_TROCA`] depois
/// de arrancar, e depois a cada [`INTERVALO_DA_TROCA`], contado do início de
/// cada volta (uma volta atrasada não empurra a seguinte). Sem família numa
/// volta não faz nada (pode entrar-se numa a meio).
pub async fn trocar_periodicamente(eu: Identity, familia: Arc<Familia>, caminho_admin: std::path::PathBuf) {
    let mut relogio = tokio::time::interval_at(tokio::time::Instant::now() + PRIMEIRA_TROCA, INTERVALO_DA_TROCA);
    relogio.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        relogio.tick().await;
        trocar_na_rede(&eu, &familia, &caminho_admin).await;
    }
}

/// Aceita um convite: entra na família e fixa a raiz.
pub fn aceitar(familia: &Familia, convite: Convite) -> Result<()> {
    familia.seguir(convite.lista)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::familia::Fundacao;
    use pombo_correio_core::familia::Acao;

    fn pasta(nome: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-troca-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Um administrador com família, em `d`.
    fn administrador(d: &Path) -> (Identity, Familia) {
        let eu = Identity::generate("Portátil");
        let f = Familia::carregar(d.join("familia.json"));
        f.criar(Fundacao::nova(&eu.public()).unwrap(), &d.join("administracao")).unwrap();
        (eu, f)
    }

    fn inscrever(f: &Familia, d: &Path, quem: &PublicIdentity) {
        let chave = f.minha_chave(&d.join("administracao")).unwrap();
        f.assinar(&chave, Acao::Inscrever { impressao: quem.fingerprint(), nome: quem.label.clone() }).unwrap();
    }

    #[test]
    fn um_convite_so_vale_assinado_para_quem_e_com_a_inscricao_dele() {
        let d = pasta("convite");
        let (a, fa) = administrador(&d);
        let n = Identity::generate("Tablet");
        let lista = || exportar(&fa.lista().unwrap()).unwrap();
        let chave = fa.minha_chave(&d.join("administracao")).unwrap();
        // Sem a inscrição de N na lista, não é convite.
        let sem = ListaEntregue::convite(&a, &chave, lista(), &n.public());
        assert_eq!(
            conferir_convite(&n.public(), &Familia::nenhuma(), &sem).unwrap_err(),
            Recusa::AssinaturaInvalida
        );
        inscrever(&fa, &d, &n.public());
        let bom = ListaEntregue::convite(&a, &chave, lista(), &n.public());
        let convite = conferir_convite(&n.public(), &Familia::nenhuma(), &bom).unwrap();
        assert_eq!(convite.de, a.public());
        assert_eq!(convite.administrador, "Portátil");
        assert_eq!(convite.familia().len(), 16);
        // Só com a identidade (um ex-membro com uma cópia), ou com uma chave
        // que não administra esta família, não é convite.
        let so_identidade = ListaEntregue::assinar(&a, Proposito::Convite, lista(), &n.public());
        assert_eq!(
            conferir_convite(&n.public(), &Familia::nenhuma(), &so_identidade).unwrap_err(),
            Recusa::AssinaturaInvalida
        );
        let estranha = ListaEntregue::convite(
            &a,
            &pombo_correio_core::familia::ChaveDeFamilia::gerar(),
            lista(),
            &n.public(),
        );
        assert_eq!(
            conferir_convite(&n.public(), &Familia::nenhuma(), &estranha).unwrap_err(),
            Recusa::AssinaturaInvalida
        );
        // Para outro aparelho, ou como troca, não serve.
        let outro = Identity::generate("Outro");
        assert!(conferir_convite(&outro.public(), &Familia::nenhuma(), &bom).is_err());
        let troca = ListaEntregue::assinar(&a, Proposito::Troca, lista(), &n.public());
        assert!(conferir_convite(&n.public(), &Familia::nenhuma(), &troca).is_err());
        // Quem já está numa família diz que já está.
        let (_, ja) = administrador(&pasta("convite-ja"));
        assert_eq!(conferir_convite(&n.public(), &ja, &bom).unwrap_err(), Recusa::JaEmFamilia);
        // Aceitar entra na família.
        let fn_ = Familia::nenhuma();
        aceitar(&fn_, convite).unwrap();
        assert!(fn_.lista().is_some());
    }

    #[test]
    fn a_troca_so_se_faz_entre_membros() {
        let d = pasta("troca");
        let (a, fa) = administrador(&d);
        let n = Identity::generate("Tablet");
        let lista = || exportar(&fa.lista().unwrap()).unwrap();
        // N ainda não é membro: A não troca com ele.
        let de_n = |l: String| ListaEntregue::assinar(&n, Proposito::Troca, l, &a.public());
        assert!(atender_troca(&a, &fa, &de_n(lista())).unwrap().is_none());
        // Inscrito, troca, e a resposta vem assinada por A para N.
        inscrever(&fa, &d, &n.public());
        let resposta = atender_troca(&a, &fa, &de_n(lista())).unwrap().unwrap();
        assert!(resposta.confere(Proposito::Troca, &n.public()));
        // Revogado, recusa-se e não se junta nada.
        let chave = fa.minha_chave(&d.join("administracao")).unwrap();
        fa.assinar(&chave, Acao::Revogar { impressao: n.public().fingerprint(), nome: "Tablet".into() }).unwrap();
        assert_eq!(atender_troca(&a, &fa, &de_n(lista())).unwrap_err(), Recusa::Revogado);
        // Assinada por outro, ou para outro, não confere.
        let intruso = Identity::generate("Intruso");
        let falsa = ListaEntregue::assinar(&intruso, Proposito::Troca, lista(), &n.public());
        assert_eq!(atender_troca(&a, &fa, &falsa).unwrap_err(), Recusa::AssinaturaInvalida);
    }
}
