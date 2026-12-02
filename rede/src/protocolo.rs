//! Tipos que atravessam a rede.
//!
//! O modelo é sempre o mesmo, seja o outro lado um dispositivo na LAN, pelo
//! Tailscale, ou o relay de casa: quem recebe expõe um servidor, quem envia
//! empurra. Manter uma só direção evita ter duas implementações de servidor.

use pombo_correio_core::{crypto::Envelope, identity::PublicIdentity};
use serde::{Deserialize, Serialize};

/// Versão do formato de fio. Muda sempre que os dois lados deixem de se
/// entender; versões diferentes recusam-se com uma mensagem, em vez de falharem
/// a meio. Começa em 2: o 1 foi usado por trabalho que se descartou.
pub const VERSAO: u32 = 2;

/// Maior pedido de oferta aceite. O manifesto leva um resumo por MiB e viaja
/// como JSON (cerca de 400 bytes por MiB de ficheiro), por isso 64 MiB chegam
/// para ficheiros de mais de 100 GiB.
pub const LIMITE_DA_OFERTA: usize = 64 << 20;

/// Proposta de transferência: o envelope com a chave, e o manifesto selado.
///
/// O manifesto vai selado porque traz o nome do ficheiro. O envelope vai em
/// claro — é a chave embrulhada e só o destinatário a consegue abrir.
#[derive(Debug, Serialize, Deserialize)]
pub struct Oferta {
    /// Ausente numa app antiga, e então vale zero.
    #[serde(default)]
    pub versao: u32,
    pub de: PublicIdentity,
    pub envelope: Envelope,
    pub manifesto_selado: Vec<u8>,
    /// Assinatura de quem envia sobre o manifesto selado.
    #[serde(with = "sig")]
    pub assinatura: [u8; 64],
    /// Porta do servidor de quem envia, para quem recebe o poder avisar de um
    /// cancelamento. Zero se não tiver servidor (o CLI a enviar), e então não se
    /// avisa — nada mau, o CLI interrompe-se com Ctrl+C.
    #[serde(default)]
    pub porta_resposta: u16,
}

/// Resposta a uma oferta.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Aceite {
    #[serde(default)]
    pub versao: u32,
    /// Identifica a transferência. É a raiz de Merkle em hexadecimal, por isso
    /// duas tentativas do mesmo ficheiro reencontram o mesmo trabalho a meio.
    pub id: String,
    /// Blocos que quem recebe já tem verificados. Zero numa transferência nova.
    pub tenho: u32,
    /// Distingue esta oferta de outra do mesmo ficheiro; vai no envio dos
    /// blocos. Vazio quando já não há blocos a enviar.
    #[serde(default)]
    pub sessao: String,
}

/// Porque é que quem recebe recusou. Viaja como código, e não como texto, para
/// cada lado o mostrar na sua língua (ver [`crate::textos`]).
///
/// Os nomes no fio são para sempre: um código novo acrescenta-se; um antigo
/// nunca muda de nome nem de sentido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recusa {
    /// Os dois lados falam versões diferentes do formato.
    VersaoDiferente,
    AssinaturaInvalida,
    /// O envelope não abre com a chave de quem recebe.
    NaoEParaMim,
    ManifestoInvalido,
    /// Quem recebe ainda não aceitou quem envia.
    PorAceitar,
    /// O mesmo ficheiro já está a ser recebido noutra ligação.
    Ocupado,
    /// Demasiadas transferências a decorrer.
    Cheio,
    /// Blocos para uma transferência que não está à espera deles.
    Desconhecida,
    /// Quem recebe cancelou.
    Cancelado,
    /// Quem recebe não conseguiu gravar.
    NaoGravou,
    /// O que já tinha chegado mudou entretanto em disco.
    Mudou,
    /// Chegou um bloco que não confere.
    NaoConfere,
    /// Os blocos não começaram onde quem recebe esperava.
    ForaDeOrdem,
    /// A ligação caiu a meio.
    Caiu,
    /// Quem envia deixou de mandar.
    Calou,
    /// Outra falha de quem recebe.
    Interno,
    /// Quem envia foi revogado pela família de quem recebe.
    Revogado,
    /// Um código que esta versão não conhece: veio de uma mais nova.
    #[serde(other)]
    Desconhecido,
}

/// O corpo de uma resposta de recusa: só o código. O pormenor fica em quem
/// recusa (pode ter caminhos e erros locais); um campo a mais, de uma versão
/// antiga ou nova, ignora-se.
#[derive(Debug, Serialize, Deserialize)]
pub struct Recusado {
    pub codigo: Recusa,
}

/// O `serde` não trata arrays de 64 por omissão; passa por Vec na fronteira.
mod sig {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8; 64], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 64], D::Error> {
        let s = String::deserialize(d)?;
        let v = hex::decode(&s).map_err(serde::de::Error::custom)?;
        v.try_into()
            .map_err(|_| serde::de::Error::custom("assinatura não tem 64 bytes"))
    }
}

/// Os dois lados de uma transferência.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lado {
    Envio,
    Rececao,
}

impl Lado {
    pub fn outro(self) -> Self {
        match self {
            Lado::Envio => Lado::Rececao,
            Lado::Rececao => Lado::Envio,
        }
    }
}

/// O que quem cancela assina: o lado de onde vem o aviso, a transferência e a
/// sessão. Com o lado, um aviso de um sentido não serve no outro.
fn aviso_de_cancelamento(de: Lado, id: &str, sessao: &str) -> Vec<u8> {
    let mut m = b"pombo-cancelar-v1\0".to_vec();
    m.push(match de {
        Lado::Envio => b'e',
        Lado::Rececao => b'r',
    });
    m.extend_from_slice(id.as_bytes());
    m.push(0);
    m.extend_from_slice(sessao.as_bytes());
    m
}

/// Assina o aviso de que `eu`, deste `lado`, cancela esta transferência.
pub fn assinar_cancelamento(eu: &pombo_correio_core::identity::Identity, de: Lado, id: &str, sessao: &str) -> Cancelamento {
    Cancelamento { assinatura: hex::encode(eu.sign(&aviso_de_cancelamento(de, id, sessao))) }
}

/// O corpo de `POST /cancelar/{id}?sessao=…`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cancelamento {
    /// Ed25519, em hexadecimal.
    pub assinatura: String,
}

impl Cancelamento {
    /// Se foi `par`, do lado `de`, quem assinou o cancelamento desta
    /// transferência.
    pub fn confere(&self, par: &PublicIdentity, de: Lado, id: &str, sessao: &str) -> bool {
        let Ok(Ok(assinatura)) = hex::decode(&self.assinatura).map(<[u8; 64]>::try_from) else {
            return false;
        };
        par.verify(&aviso_de_cancelamento(de, id, sessao), &assinatura).is_ok()
    }
}

#[cfg(test)]
mod testes_cancelamento {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn so_confere_quem_assinou_esta_transferencia_deste_lado() {
        let (eu, outro) = (Identity::generate("emissor"), Identity::generate("outro"));
        let aviso = assinar_cancelamento(&eu, Lado::Envio, "raiz", "5e55");
        assert!(aviso.confere(&eu.public(), Lado::Envio, "raiz", "5e55"));
        // Outro aparelho, outra transferência, outra sessão, o outro sentido.
        assert!(!aviso.confere(&outro.public(), Lado::Envio, "raiz", "5e55"));
        assert!(!aviso.confere(&eu.public(), Lado::Envio, "outra", "5e55"));
        assert!(!aviso.confere(&eu.public(), Lado::Envio, "raiz", "5e56"));
        assert!(!aviso.confere(&eu.public(), Lado::Rececao, "raiz", "5e55"));
        // As fronteiras entre campos contam: «ab»+«c» não é «a»+«bc».
        let junto = assinar_cancelamento(&eu, Lado::Envio, "ab", "c");
        assert!(!junto.confere(&eu.public(), Lado::Envio, "a", "bc"));
        // Lixo não rebenta.
        assert!(!Cancelamento { assinatura: "zz".into() }.confere(&eu.public(), Lado::Envio, "raiz", "5e55"));
    }
}
