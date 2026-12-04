//! O painel da família: o retrato para mostrar e as ações de quem administra.
//!
//! A app e o terminal usam os dois isto; só diferem em como o mostram. Os nomes
//! saem já limpos ([`crate::mostravel`]): vêm de atos que outros assinaram.

use std::path::Path;

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    familia::{Acao, Chave, ChaveDeFamilia, Impressao, Lista, Pertenca},
    identity::PublicIdentity,
    raiz,
};
use serde::Serialize;

use crate::{
    familia::{Familia, carregar_administracao, gravar_administracao},
    mostravel,
};

/// Um administrador em funções.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AdminVisto {
    /// A chave pública, em hexadecimal.
    pub chave: String,
    pub nome: String,
    /// É a chave de administração deste aparelho.
    pub este: bool,
}

/// Um pedido de retirada.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PedidoVisto {
    pub id: String,
    /// Quem pediu.
    pub autor: String,
    /// Quem sai: a chave (hexadecimal) e o nome.
    pub visado: String,
    pub nome: String,
    pub cancelado: bool,
    /// Já não pode valer: quem pediu ou o visado saiu entretanto, ou o visado
    /// ficaria o último.
    pub nao_se_aplica: bool,
    /// Horas que faltam para valer neste aparelho; `None` se já vale, foi
    /// cancelado ou não se aplica.
    pub falta_horas: Option<u64>,
    /// É contra este aparelho: pode cancelá-lo.
    pub contra_mim: bool,
}

/// Um aparelho da lista.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Aparelho {
    /// A impressão digital completa, em hexadecimal.
    pub impressao: String,
    pub nome: String,
    /// É este aparelho.
    pub este: bool,
    /// O nome do administrador cuja chave este aparelho guarda (em funções),
    /// se a nomeação o disse. Revogar o aparelho não tira a chave.
    pub administra: Option<String>,
}

/// Uma linha do registo de ações. A frase faz-se em quem mostra.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Linha {
    /// Segundos desde 1970, pelo relógio de quem assinou: só para mostrar.
    pub quando: u64,
    /// Quem assinou: o nome do administrador, ou `None` se foi a raiz.
    pub autor: Option<String>,
    /// `nomear`, `inscrever`, `revogar`, `validade`, `retirar`,
    /// `pedir_retirada`, `cancelar_retirada` ou `desconhecida` (as presenças
    /// não aparecem).
    pub acao: &'static str,
    /// Sobre quem: um nome; na validade, os dias ou `nunca`.
    pub alvo: String,
}

/// O retrato da família, para mostrar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Painel {
    /// O início da chave da raiz: identifica a família à vista.
    pub familia: String,
    /// Dias que a lista ainda vale neste aparelho; `None` se não expira.
    pub resta_dias: Option<u64>,
    /// A lista expirou neste aparelho: os membros já não são aceites (as
    /// revogações continuam). Recomeça com um ato novo de um administrador.
    pub expirada: bool,
    /// A validade escolhida, em dias; `None` é nunca.
    pub validade: Option<u32>,
    pub administradores: Vec<AdminVisto>,
    /// Nomeados à espera de um lugar (raro); a raiz pode retirá-los.
    pub reserva: Vec<AdminVisto>,
    pub pedidos: Vec<PedidoVisto>,
    /// No máximo [`MAIS_MEMBROS`], por nome.
    pub membros: Vec<Aparelho>,
    /// Quantos membros há.
    pub membros_total: usize,
    /// No máximo [`MAIS_MEMBROS`]; primeiro os que ainda guardam uma chave
    /// de administração em funções (o painel avisa).
    pub revogados: Vec<Aparelho>,
    /// Quantos revogados há.
    pub revogados_total: usize,
    /// Nenhum membro reconhece este aparelho (ver [`Familia::desconhecida`]):
    /// pode ser a cópia velha de um administrador retirado. Pode sair-se.
    pub desconhecida: bool,
    /// Do mais recente para o mais antigo, no máximo [`LINHAS_DO_REGISTO`].
    pub registo: Vec<Linha>,
    /// Quantas linhas tem o registo inteiro.
    pub registo_total: usize,
    /// Este aparelho é administrador em funções.
    pub administro: bool,
}

const DIA: u64 = 24 * 60 * 60;

/// Quantas linhas do registo vão no painel: o registo nunca encolhe, e uma
/// lista grande não pode congelar quem a mostra.
pub const LINHAS_DO_REGISTO: usize = 200;

/// Quantos membros vão no painel: uma casa tem dezenas; uma lista hostil
/// pode ter dezenas de milhares, e cada um é uma linha com botões.
pub const MAIS_MEMBROS: usize = 500;

/// O maior `quando` que se mostra (31-12-9999): é assinado por quem assina,
/// e um valor absurdo não pode partir quem formata datas.
pub(crate) const MAIOR_QUANDO: u64 = 253_402_300_799;

/// Lê um ficheiro da raiz de `leitor`, no máximo o tamanho que um pode ter.
pub fn ler_raiz_de(leitor: impl std::io::Read) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    leitor.take(raiz::MAIOR_FICHEIRO as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > raiz::MAIOR_FICHEIRO {
        bail!("não é um ficheiro da raiz (grande demais)");
    }
    Ok(bytes)
}

/// Lê o ficheiro da raiz em `caminho`: só um ficheiro normal (abrir um FIFO
/// prendia o programa).
pub fn ler_ficheiro_da_raiz(caminho: &Path) -> Result<Vec<u8>> {
    let tipo = std::fs::metadata(caminho).with_context(|| format!("não consegui abrir {}", caminho.display()))?;
    if !tipo.is_file() {
        bail!("{} não é um ficheiro da raiz", caminho.display());
    }
    let ficheiro = std::fs::File::open(caminho).with_context(|| format!("não consegui abrir {}", caminho.display()))?;
    ler_raiz_de(ficheiro).with_context(|| caminho.display().to_string())
}

fn nome_da_acao(acao: &Acao) -> &'static str {
    match acao {
        Acao::Nomear { .. } => "nomear",
        Acao::Inscrever { .. } => "inscrever",
        Acao::Revogar { .. } => "revogar",
        Acao::Validade { .. } => "validade",
        Acao::Retirar { .. } => "retirar",
        Acao::PedirRetirada { .. } => "pedir_retirada",
        Acao::CancelarRetirada { .. } => "cancelar_retirada",
        Acao::Presenca => "presenca",
        Acao::Desconhecida => "desconhecida",
    }
}

/// O nome com que a raiz nomeou cada administrador, também os que já saíram.
fn nomes_dos_administradores(lista: &Lista) -> std::collections::BTreeMap<Chave, String> {
    lista
        .registo()
        .into_iter()
        .filter_map(|e| match &e.acao {
            Acao::Nomear { admin, nome, .. } if e.autor == lista.raiz() => {
                Some((*admin, mostravel(nome)))
            }
            _ => None,
        })
        .collect()
}

impl Familia {
    /// A chave de administração deste aparelho, se for desta família.
    pub fn minha_chave(&self, caminho_admin: &Path) -> Option<ChaveDeFamilia> {
        carregar_administracao(caminho_admin, &self.lista()?.raiz())
    }

    /// O retrato para mostrar; `None` sem família. `eu` marca este aparelho.
    pub fn painel(&self, caminho_admin: &Path, eu: &PublicIdentity) -> Option<Painel> {
        let lista = self.lista()?;
        let cumpridos = self.cumpridos();
        let minha = self.minha_chave(caminho_admin).map(|k| k.publica());
        let nomes = nomes_dos_administradores(&lista);
        let nome_de = |k: &Chave| nomes.get(k).cloned().unwrap_or_else(|| hex::encode(&k[..4]));
        let em_funcoes = lista.administradores(&cumpridos);
        let visto = |(k, nome): (Chave, String)| AdminVisto { chave: hex::encode(k), nome: mostravel(&nome), este: Some(k) == minha };
        let administradores: Vec<AdminVisto> = em_funcoes.clone().into_iter().map(visto).collect();
        let reserva = lista.reserva(&cumpridos).into_iter().map(visto).collect();
        // Calculados uma vez: o registo consulta-os por linha.
        let todos_os_pedidos = lista.pedidos();
        let pedidos = todos_os_pedidos
            .iter()
            .map(|p| {
                let cumprido = cumpridos.contains(&p.id);
                let visado_em_funcoes = em_funcoes.contains_key(&p.admin);
                // Cumprido e o visado ainda lá, ou por cumprir sem quem pediu
                // ou sem o visado em funções: a vista ignora-o.
                let nao_se_aplica = !p.cancelado
                    && if cumprido {
                        visado_em_funcoes
                    } else {
                        !visado_em_funcoes || !em_funcoes.contains_key(&p.autor) || em_funcoes.len() < 2
                    };
                let falta = if p.cancelado || nao_se_aplica { None } else { self.falta(&p.id).filter(|f| !f.is_zero()) };
                PedidoVisto {
                    id: hex::encode(p.id),
                    autor: nome_de(&p.autor),
                    visado: hex::encode(p.admin),
                    nome: mostravel(&p.nome),
                    cancelado: p.cancelado,
                    nao_se_aplica,
                    falta_horas: falta.map(|f| f.as_secs().div_ceil(3600)),
                    contra_mim: !p.cancelado && !nao_se_aplica && Some(p.admin) == minha,
                }
            })
            .collect();
        let nome_do_pedido: std::collections::BTreeMap<_, _> =
            todos_os_pedidos.iter().map(|p| (p.id, mostravel(&p.nome))).collect();
        let este = eu.fingerprint();
        let administra: std::collections::BTreeMap<Impressao, String> = em_funcoes
            .iter()
            .filter_map(|(k, nome)| Some((lista.aparelho_de(k)?, mostravel(nome))))
            .collect();
        let aparelho = |i: &Impressao, nome: &str| Aparelho {
            impressao: hex::encode(i),
            nome: mostravel(nome),
            este: *i == este,
            administra: administra.get(i).cloned(),
        };
        let todos_os_membros = lista.membros(&cumpridos);
        let membros_total = todos_os_membros.len();
        let mut membros: Vec<Aparelho> = todos_os_membros
            .iter()
            .map(|(i, n)| aparelho(i, n))
            .collect();
        membros.sort_by(|a, b| b.este.cmp(&a.este).then_with(|| a.nome.cmp(&b.nome)));
        membros.truncate(MAIS_MEMBROS);
        let revogados_set = lista.revogados(&cumpridos);
        let mut ja_postos = std::collections::BTreeSet::new();
        let mut revogados: Vec<Aparelho> = Vec::new();
        let atos = lista.registo();
        for e in &atos {
            if let Acao::Revogar { impressao, nome } = &e.acao
                && revogados_set.contains(impressao)
                && ja_postos.insert(*impressao)
            {
                revogados.push(aparelho(impressao, nome));
            }
        }
        let revogados_total = revogados.len();
        revogados.sort_by_key(|r| r.administra.is_none());
        revogados.truncate(MAIS_MEMBROS);
        // As presenças são uma por semana e por administrador: encheriam o
        // registo sem dizer nada a quem o lê.
        let visiveis: Vec<_> = atos.iter().rev().filter(|e| !matches!(e.acao, Acao::Presenca)).collect();
        let registo_total = visiveis.len();
        let registo = visiveis
            .into_iter()
            .take(LINHAS_DO_REGISTO)
            .map(|e| {
                let autor = (e.autor != lista.raiz()).then(|| nome_de(&e.autor));
                let alvo = match &e.acao {
                    Acao::Nomear { nome, .. }
                    | Acao::Inscrever { nome, .. }
                    | Acao::Revogar { nome, .. }
                    | Acao::Retirar { nome, .. }
                    | Acao::PedirRetirada { nome, .. } => mostravel(nome),
                    Acao::Validade { dias } => dias.map_or_else(|| "nunca".into(), |d| d.to_string()),
                    Acao::CancelarRetirada { pedido } => nome_do_pedido.get(pedido).cloned().unwrap_or_default(),
                    Acao::Presenca | Acao::Desconhecida => String::new(),
                };
                Linha { quando: e.quando.min(MAIOR_QUANDO), autor, acao: nome_da_acao(&e.acao), alvo }
            })
            .collect();
        let resta = self.resta();
        Some(Painel {
            familia: hex::encode(&lista.raiz()[..8]),
            resta_dias: resta.map(|r| r.as_secs().div_ceil(DIA)),
            expirada: self.expirada(),
            validade: lista.dias_de_validade(&cumpridos),
            administro: administradores.iter().any(|a| a.este),
            administradores,
            reserva,
            pedidos,
            membros,
            membros_total,
            revogados,
            revogados_total,
            desconhecida: self.desconhecida(eu),
            registo,
            registo_total,
        })
    }

    /// A raiz a partir do código em papel, se for a desta família.
    pub fn raiz_do_papel(&self, codigo: &str) -> Result<ChaveDeFamilia> {
        let chave = raiz::de_papel(codigo)?;
        if !self.e_a_raiz(&chave.publica()) {
            bail!("é uma raiz válida, mas de outra família");
        }
        Ok(chave)
    }

    /// Confere, sem palavra-passe, que o ficheiro é a raiz desta família.
    pub fn conferir_ficheiro_da_raiz(&self, bytes: &[u8]) -> Result<()> {
        if !self.e_a_raiz(&raiz::raiz_do_ficheiro(bytes)?) {
            bail!("esse ficheiro é a raiz de outra família");
        }
        Ok(())
    }

    /// A raiz a partir do ficheiro cifrado, se for a desta família.
    pub fn raiz_do_ficheiro(&self, bytes: &[u8], palavra_passe: &str) -> Result<ChaveDeFamilia> {
        self.conferir_ficheiro_da_raiz(bytes)?;
        Ok(raiz::decifrar(bytes, palavra_passe)?)
    }

    fn chave_de_quem_administra(&self, caminho_admin: &Path) -> Result<ChaveDeFamilia> {
        self.minha_chave(caminho_admin).context("este aparelho não tem chave de administração desta família")
    }

    /// Com a raiz, nomeia este aparelho (`eu`) administrador: gera a chave,
    /// grava-a em `caminho_admin` e assina. É a recuperação de um aparelho de
    /// administração perdido.
    pub fn nomear_este(
        &self,
        raiz: &ChaveDeFamilia,
        eu: &PublicIdentity,
        caminho_admin: &Path,
    ) -> Result<()> {
        let nome = eu.label.as_str();
        let lista = self
            .lista()
            .context("este aparelho não está em nenhuma família")?;
        let cumpridos = self.cumpridos();
        if self.minha_chave(caminho_admin).is_some_and(|k| lista.administradores(&cumpridos).contains_key(&k.publica())) {
            bail!("este aparelho já é administrador");
        }
        let nova = ChaveDeFamilia::gerar();
        let acao = Acao::Nomear {
            admin: nova.publica(),
            nome: mostravel(nome),
            aparelho: Some(eu.fingerprint()),
        };
        // Antes de gravar a chave: se não fizer nada, não fica nada em disco.
        if let Some(porque) = lista.porque_nao(&raiz.publica(), &acao, &cumpridos) {
            bail!("{porque}");
        }
        // A lista primeiro: se falhar, não fica uma chave que ninguém nomeou
        // (nem por cima de uma antiga). Se depois falhar a chave, fica um
        // administrador sem chave, que a raiz retira.
        self.assinar(raiz, acao)?;
        gravar_administracao(caminho_admin, &lista.raiz(), &nova)
            .context("este aparelho foi nomeado, mas a chave não ficou gravada; retira-o com a raiz e nomeia de novo")
    }

    /// Retira o administrador `admin`: com a `raiz`, na hora; sem ela, um
    /// pedido assinado pela chave deste aparelho, que espera 48 h.
    pub fn retirar(&self, admin: &Chave, raiz: Option<&ChaveDeFamilia>, caminho_admin: &Path) -> Result<()> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        let cumpridos = self.cumpridos();
        let mut candidatos = lista.administradores(&cumpridos);
        // Quem está na reserva só a raiz o tira.
        if raiz.is_some() {
            candidatos.extend(lista.reserva(&cumpridos));
        }
        let nome = candidatos.remove(admin).context("não é administrador")?;
        let mantem = lista.atos_de(admin);
        // As revogações do retirado só alcançam os aparelhos conhecidos agora.
        match raiz {
            Some(raiz) => self.assinar(
                raiz,
                Acao::Retirar {
                    admin: *admin,
                    nome,
                    mantem,
                },
            ),
            None => {
                let eu = self.chave_de_quem_administra(caminho_admin)?;
                self.assinar(
                    &eu,
                    Acao::PedirRetirada {
                        admin: *admin,
                        nome,
                        mantem,
                    },
                )
            }
        }
    }

    /// Cancela os pedidos abertos contra `visado`: com a `raiz`, contra
    /// qualquer um; sem ela, só contra este aparelho (e `visado` é ignorado).
    /// Devolve quantos cancelou.
    pub fn cancelar_pedidos(&self, visado: &Chave, raiz: Option<&ChaveDeFamilia>, caminho_admin: &Path) -> Result<usize> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        let (chave, visado) = match raiz {
            Some(raiz) => (ChaveDeFamilia::de_bytes(raiz.bytes()), *visado),
            None => {
                let eu = self.chave_de_quem_administra(caminho_admin)?;
                let k = eu.publica();
                (eu, k)
            }
        };
        let abertos: Vec<_> = lista.pedidos().into_iter().filter(|p| !p.cancelado && p.admin == visado).collect();
        for p in &abertos {
            self.assinar(&chave, Acao::CancelarRetirada { pedido: p.id })?;
        }
        Ok(abertos.len())
    }

    /// Revoga um membro, para sempre, com a chave deste aparelho.
    pub fn revogar(&self, impressao: &Impressao, caminho_admin: &Path) -> Result<()> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        // Revogar quem já o foi recusa-se no `porque_nao`, como os outros atos inúteis.
        let nome = match lista.pertenca(impressao, &self.cumpridos()) {
            Pertenca::Membro { nome } => nome,
            Pertenca::Revogado => String::new(),
            Pertenca::Fora => bail!("não é membro desta família"),
        };
        let eu = self.chave_de_quem_administra(caminho_admin)?;
        self.assinar(&eu, Acao::Revogar { impressao: *impressao, nome })
    }

    /// Revoga o membro com este nome, ou cuja impressão começa por `nome`
    /// (pelo menos 4 algarismos). Procura na lista inteira, não no painel,
    /// que mostra só os primeiros [`MAIS_MEMBROS`].
    pub fn revogar_por_nome(&self, nome: &str, caminho_admin: &Path) -> Result<()> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        let membros: Vec<(String, String)> =
            lista.membros(&self.cumpridos()).into_iter().map(|(i, n)| (hex::encode(i), mostravel(&n))).collect();
        let impressao = escolher(membros.iter().map(|(i, n)| (i.as_str(), n.as_str())), nome, "nenhum membro")?;
        let impressao: Impressao = hex::decode(impressao).ok().and_then(|v| v.try_into().ok()).expect("hexadecimal da lista");
        self.revogar(&impressao, caminho_admin)
    }

    /// Muda a validade da lista: um dos `VALIDADES`, ou `None` (nunca).
    pub fn mudar_validade(&self, dias: Option<u32>, caminho_admin: &Path) -> Result<()> {
        let eu = self.chave_de_quem_administra(caminho_admin)?;
        self.assinar(&eu, Acao::Validade { dias })
    }
}

/// O único candidato `(chave, nome)` com este nome, ou cuja chave (em
/// hexadecimal) começa por `nome`; devolve a chave.
pub fn escolher<'a>(candidatos: impl Iterator<Item = (&'a str, &'a str)>, nome: &str, o_que: &str) -> Result<String> {
    let nome_hex = nome.to_ascii_lowercase();
    // Por chave, não por vizinhos: o mesmo visado pode ter vários pedidos.
    let achados: Vec<&str> = candidatos
        .filter(|(chave, n)| *n == nome || (nome.len() >= 4 && chave.starts_with(&nome_hex)))
        .map(|(chave, _)| chave)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    match achados.as_slice() {
        [um] => Ok((*um).to_string()),
        [] => bail!("não há {o_que} «{}»", mostravel(nome)),
        _ => bail!("há mais de um «{}»: usa o início da impressão ou da chave", mostravel(nome)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::familia::Fundacao;
    use pombo_correio_core::identity::Identity;

    struct Casa {
        pasta: std::path::PathBuf,
        familia: Familia,
        raiz: ChaveDeFamilia,
        eu: PublicIdentity,
    }

    impl Drop for Casa {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.pasta);
        }
    }

    impl Casa {
        fn nova(nome: &str) -> Self {
            let pasta = std::env::temp_dir().join(format!("pombo-painel-{nome}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&pasta);
            let eu = Identity::generate("Portátil").public();
            let familia = Familia::carregar(pasta.join("familia.json"));
            let fundacao = Fundacao::nova(&eu).unwrap();
            let raiz = ChaveDeFamilia::de_bytes(fundacao.raiz().bytes());
            familia.criar(fundacao, &pasta.join("administracao")).unwrap();
            Self { pasta, familia, raiz, eu }
        }

        fn admin(&self) -> std::path::PathBuf {
            self.pasta.join("administracao")
        }

        fn painel(&self) -> Painel {
            self.familia.painel(&self.admin(), &self.eu).unwrap()
        }
    }

    /// 10 000 revogações e um `quando` absurdo: o painel sai depressa, com o
    /// registo cortado, e a data não passa de 9999.
    #[test]
    fn o_mesmo_visado_em_pedidos_afastados_e_um_so() {
        let candidatos = [("aaaa1111", "Tablet"), ("bbbb2222", "Telefone"), ("aaaa1111", "Tablet")];
        assert_eq!(escolher(candidatos.into_iter(), "Tablet", "nada").unwrap(), "aaaa1111");
        assert_eq!(escolher(candidatos.into_iter(), "BBBB", "nada").unwrap(), "bbbb2222");
        assert!(escolher(candidatos.into_iter(), "bbb", "nada").is_err(), "menos de 4 algarismos");
    }

    #[test]
    fn uma_lista_grande_ou_hostil_nao_congela_nem_parte_o_painel() {
        let casa = Casa::nova("grande");
        let chave = casa.familia.minha_chave(&casa.admin()).unwrap();
        let mut l = casa.familia.lista().unwrap();
        for i in 0..10_000u32 {
            let mut impressao = [0u8; 32];
            impressao[..4].copy_from_slice(&i.to_be_bytes());
            l.assinar(&chave, Acao::Revogar { impressao, nome: format!("n{i}") }, 1).unwrap();
        }
        l.assinar(&chave, Acao::Validade { dias: Some(365) }, u64::MAX).unwrap();
        casa.familia.juntar(&l).unwrap();
        let inicio = std::time::Instant::now();
        let p = casa.painel();
        let demorou = inicio.elapsed();
        assert!(demorou < std::time::Duration::from_secs(3), "o painel levou {demorou:?}");
        assert_eq!(p.revogados.len(), MAIS_MEMBROS);
        assert_eq!(p.revogados_total, 10_000);
        assert_eq!(p.registo.len(), LINHAS_DO_REGISTO);
        assert_eq!(p.registo_total, 10_003);
        assert_eq!(p.registo[0].quando, MAIOR_QUANDO);
    }

    /// B pede a retirada de A; a raiz retira B antes: o pedido já não vale, e
    /// o painel não conta horas para ele.
    #[test]
    fn um_pedido_que_ja_nao_pode_valer_diz_se() {
        let casa = Casa::nova("nao-se-aplica");
        let b = ChaveDeFamilia::gerar();
        casa.familia
            .assinar(
                &casa.raiz,
                Acao::Nomear {
                    admin: b.publica(),
                    nome: "B".into(),
                    aparelho: None,
                },
            )
            .unwrap();
        let a = casa
            .painel()
            .administradores
            .into_iter()
            .find(|x| x.este)
            .unwrap()
            .chave;
        let a: Chave = hex::decode(a).unwrap().try_into().unwrap();
        casa.familia
            .assinar(
                &b,
                Acao::PedirRetirada {
                    admin: a,
                    nome: "A".into(),
                    mantem: vec![],
                },
            )
            .unwrap();
        assert!(!casa.painel().pedidos[0].nao_se_aplica);
        assert!(casa.painel().pedidos[0].contra_mim);
        casa.familia
            .assinar(
                &casa.raiz,
                Acao::Retirar {
                    admin: b.publica(),
                    nome: "B".into(),
                    mantem: vec![],
                },
            )
            .unwrap();
        let p = casa.painel();
        assert!(p.pedidos[0].nao_se_aplica && p.pedidos[0].falta_horas.is_none() && !p.pedidos[0].contra_mim);
    }

    /// O aparelho que fundou guarda a chave de administração, e o painel
    /// di-lo (revogá-lo não a tira). Muitos membros: só os primeiros 500.
    #[test]
    fn o_painel_diz_que_aparelho_administra_e_limita_os_membros() {
        let casa = Casa::nova("administra");
        let p = casa.painel();
        let eu = p.membros.iter().find(|m| m.este).unwrap();
        assert_eq!(eu.administra.as_deref(), Some("Portátil"));
        let chave = casa.familia.minha_chave(&casa.admin()).unwrap();
        let mut l = casa.familia.lista().unwrap();
        for i in 0..600u32 {
            let mut impressao = [0u8; 32];
            impressao[..4].copy_from_slice(&(i + 1).to_be_bytes());
            l.assinar(
                &chave,
                Acao::Inscrever {
                    impressao,
                    nome: format!("m{i:03}"),
                },
                1,
            )
            .unwrap();
        }
        casa.familia.juntar(&l).unwrap();
        let p = casa.painel();
        assert_eq!(p.membros.len(), MAIS_MEMBROS);
        assert_eq!(p.membros_total, 601);
        assert!(p.membros[0].este, "este aparelho vem primeiro");
    }

    #[test]
    fn a_reserva_aparece_no_painel() {
        let casa = Casa::nova("reserva");
        let mut l = casa.familia.lista().unwrap();
        for nome in ["B", "C", "D"] {
            l.assinar(
                &casa.raiz,
                Acao::Nomear {
                    admin: ChaveDeFamilia::gerar().publica(),
                    nome: nome.into(),
                    aparelho: None,
                },
                1,
            )
            .unwrap();
        }
        casa.familia.juntar(&l).unwrap();
        let p = casa.painel();
        assert_eq!(p.administradores.len(), 3);
        assert_eq!(p.reserva.iter().map(|a| a.nome.as_str()).collect::<Vec<_>>(), ["D"]);
    }

    #[test]
    fn o_painel_de_uma_familia_nova() {
        let c = Casa::nova("nova");
        let p = c.painel();
        assert!(p.administro);
        assert_eq!(p.administradores.len(), 1);
        assert!(p.administradores[0].este);
        assert_eq!(p.membros.len(), 1);
        assert!(p.membros[0].este);
        assert_eq!(p.validade, Some(90));
        assert_eq!(p.resta_dias, Some(90));
        // O registo, do mais recente: inscrever este aparelho, nomear pela raiz.
        let acoes: Vec<_> = p.registo.iter().map(|l| (l.acao, l.autor.is_none())).collect();
        assert_eq!(acoes, [("inscrever", false), ("nomear", true)]);
    }

    #[test]
    fn revogar_e_validade_aparecem_no_painel_e_no_registo() {
        let c = Casa::nova("revogar");
        let outro = Identity::generate("Tablet").public();
        let eu = c.familia.minha_chave(&c.admin()).unwrap();
        c.familia
            .assinar(&eu, Acao::Inscrever { impressao: outro.fingerprint(), nome: "Tablet\u{202e}".into() })
            .unwrap();
        c.familia.revogar(&outro.fingerprint(), &c.admin()).unwrap();
        assert!(c.familia.revogar(&outro.fingerprint(), &c.admin()).is_err(), "revogar duas vezes");
        assert!(c.familia.revogar(&[9; 32], &c.admin()).is_err(), "quem não é membro");
        c.familia.mudar_validade(Some(365), &c.admin()).unwrap();
        assert!(c.familia.mudar_validade(Some(7), &c.admin()).is_err(), "validade que não existe");
        let p = c.painel();
        assert_eq!(p.membros.len(), 1);
        assert_eq!(p.revogados.len(), 1);
        // O nome sai limpo, sem o carácter que vira o texto.
        assert!(!p.revogados[0].nome.contains('\u{202e}'));
        assert_eq!(p.validade, Some(365));
        assert_eq!(p.registo[0].acao, "validade");
        assert_eq!(p.registo[0].alvo, "365");
        assert_eq!(p.registo[1].acao, "revogar");
    }

    #[test]
    fn retirar_e_cancelar_pelo_painel() {
        let c = Casa::nova("retirar");
        // Um segundo administrador, nomeado pela raiz noutra pasta de dados.
        let outra = c.pasta.join("outro");
        std::fs::create_dir_all(&outra).unwrap();
        c.familia
            .nomear_este(
                &c.raiz,
                &Identity::generate("Outro").public(),
                &outra.join("administracao"),
            )
            .unwrap();
        assert!(
            c.familia
                .nomear_este(&c.raiz, &Identity::generate("Outro").public(), &c.admin())
                .is_err(),
            "já é administrador"
        );
        let p = c.painel();
        assert_eq!(p.administradores.len(), 2);
        let visado: Chave = hex::decode(&p.administradores.iter().find(|a| !a.este).unwrap().chave).unwrap().try_into().unwrap();

        // Um pedido, à espera; o visado cancela-o.
        c.familia.retirar(&visado, None, &c.admin()).unwrap();
        let p = c.painel();
        assert_eq!(p.pedidos.len(), 1);
        assert!(p.pedidos[0].falta_horas.is_some_and(|h| h == 48));
        assert!(!p.pedidos[0].contra_mim);
        let visto_pelo_visado = c.familia.painel(&outra.join("administracao"), &c.eu).unwrap();
        assert!(visto_pelo_visado.pedidos[0].contra_mim);
        assert_eq!(c.familia.cancelar_pedidos(&[0; 32], None, &outra.join("administracao")).unwrap(), 1);
        assert!(c.painel().pedidos[0].cancelado);

        // Outro pedido, que a raiz cancela (o visado não precisa de estar).
        c.familia.retirar(&visado, None, &c.admin()).unwrap();
        assert_eq!(c.familia.cancelar_pedidos(&visado, Some(&c.raiz), &c.admin()).unwrap(), 1);
        assert!(c.painel().pedidos.iter().all(|x| x.cancelado));
        assert_eq!(c.painel().administradores.len(), 2);

        // Com a raiz, na hora.
        c.familia.retirar(&visado, Some(&c.raiz), &c.admin()).unwrap();
        assert_eq!(c.painel().administradores.len(), 1);
        assert_eq!(c.painel().registo[0].acao, "retirar");
    }

    #[test]
    fn nomear_que_nao_grava_a_lista_nao_deixa_chave_orfa() {
        let c = Casa::nova("orfa");
        // Um ato estragado no ficheiro: a lista não se grava por cima.
        let caminho = c.pasta.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&caminho).unwrap()).unwrap();
        // A inscrição (estragar a nomeação deixava sem família, e o erro seria outro).
        let i = g["lista"]["atos"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["corpo"].as_str().unwrap().contains("\"inscrever\""))
            .unwrap();
        let assinatura = g["lista"]["atos"][i]["assinatura"].as_str().unwrap().to_string();
        let trocada = format!("{}{}", if assinatura.starts_with('0') { '1' } else { '0' }, &assinatura[1..]);
        g["lista"]["atos"][i]["assinatura"] = trocada.into();
        std::fs::write(&caminho, serde_json::to_vec(&g).unwrap()).unwrap();
        let familia = Familia::carregar(caminho);
        assert!(familia.problema().is_some_and(|p| p.contains("não valem")));
        let outra = c.pasta.join("outro-administracao");
        assert!(
            familia
                .nomear_este(&c.raiz, &Identity::generate("Outro").public(), &outra)
                .is_err()
        );
        assert!(!outra.exists(), "ficou uma chave que a lista não tem");
    }

    /// O outro lado do D5: a lista grava, a chave não. Fica um administrador
    /// sem chave na lista, que a raiz retira, e o erro diz como.
    #[test]
    fn nomear_que_nao_grava_a_chave_diz_como_sair() {
        let c = Casa::nova("chave-falha");
        // Uma pasta no lugar do ficheiro da chave: gravar falha.
        let outra = c.pasta.join("outra-administracao");
        std::fs::create_dir_all(outra.join("x")).unwrap();
        let erro = c
            .familia
            .nomear_este(&c.raiz, &Identity::generate("Outro").public(), &outra)
            .unwrap_err()
            .to_string();
        assert!(erro.contains("retira-o com a raiz"), "{erro}");
        assert_eq!(c.painel().administradores.len(), 2, "a nomeação ficou na lista");
    }

    #[test]
    fn a_raiz_so_vale_se_for_desta_familia() {
        let c = Casa::nova("raiz");
        let papel = raiz::para_papel(&c.raiz).join(" ");
        assert!(c.familia.raiz_do_papel(&papel).is_ok());
        let outra = raiz::para_papel(&ChaveDeFamilia::gerar()).join(" ");
        assert!(c.familia.raiz_do_papel(&outra).unwrap_err().to_string().contains("outra família"));
        let ficheiro = raiz::cifrar(&c.raiz, "uma frase qualquer de teste");
        assert!(c.familia.raiz_do_ficheiro(&ficheiro, "uma frase qualquer de teste").is_ok());
        assert!(c.familia.raiz_do_ficheiro(&ficheiro, "errada").is_err());
        let alheio = raiz::cifrar(&ChaveDeFamilia::gerar(), "x");
        assert!(c.familia.conferir_ficheiro_da_raiz(&alheio).is_err());
    }

    #[test]
    fn ler_o_ficheiro_da_raiz_tem_limite() {
        assert!(ler_raiz_de(&[0u8; raiz::MAIOR_FICHEIRO][..]).is_ok());
        assert!(ler_raiz_de(&[0u8; raiz::MAIOR_FICHEIRO + 1][..]).is_err());
        assert!(ler_ficheiro_da_raiz(&std::env::temp_dir()).is_err(), "uma pasta");
    }
}
