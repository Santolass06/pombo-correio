//! Os textos que a camada de rede entrega para mostrar, num só sítio.
//!
//! O que atravessa a rede é o código ([`Recusa`]); cada lado escolhe aqui o
//! texto. Traduzir (no S16) é acrescentar uma língua a este ficheiro, sem mexer
//! no protocolo nem no resto do código.

use crate::protocolo::Recusa;

/// O texto de uma recusa para **quem recebe**, que é quem a deu.
pub fn para_quem_recebe(r: Recusa) -> &'static str {
    match r {
        Recusa::VersaoDiferente => "as duas apps são de versões diferentes — atualiza a mais antiga",
        Recusa::AssinaturaInvalida => "a assinatura da oferta não confere",
        Recusa::NaoEParaMim => "a oferta não era para este aparelho",
        Recusa::ManifestoInvalido => "a descrição do ficheiro chegou estragada",
        Recusa::PorAceitar => "um aparelho ainda por aceitar quis enviar",
        Recusa::Ocupado => "este ficheiro já está a ser recebido noutra ligação — tenta daqui a pouco",
        Recusa::Cheio => "há demasiadas transferências a decorrer — tenta daqui a pouco",
        Recusa::Desconhecida => "chegaram blocos de uma transferência que já não estava à espera",
        Recusa::Cancelado => "cancelado",
        Recusa::NaoGravou => "não consegui gravar o ficheiro",
        Recusa::Mudou => "o que já tinha chegado foi alterado ou apagado — envia de novo",
        Recusa::NaoConfere => "chegou um bloco que não confere — tenta enviar de novo",
        Recusa::ForaDeOrdem => "os blocos não começaram onde deviam — tenta enviar de novo",
        Recusa::Caiu => "a ligação a quem enviava caiu — podes pedir de novo",
        Recusa::Calou => "quem enviava deixou de responder — podes pedir de novo",
        Recusa::Interno => "falhou do lado deste aparelho",
        Recusa::Revogado => "um aparelho revogado pela família quis enviar",
        Recusa::JaEmFamilia => "chegou um convite, mas este aparelho já está numa família",
        Recusa::Desconhecido => "recusado",
    }
}

/// O texto de uma recusa para **quem envia**, que a recebeu do destino.
pub fn para_quem_envia(r: Recusa) -> &'static str {
    match r {
        Recusa::VersaoDiferente => "o destino tem uma versão diferente da app — atualiza a mais antiga",
        Recusa::AssinaturaInvalida => "o destino não reconheceu a assinatura deste aparelho",
        Recusa::NaoEParaMim => "o destino diz que a oferta não era para ele — confirma o endereço",
        Recusa::ManifestoInvalido => "o destino não conseguiu ler a descrição do ficheiro",
        Recusa::PorAceitar => "o destino ainda não aceitou este aparelho",
        Recusa::Ocupado => "o destino já está a receber este ficheiro noutra ligação — tenta daqui a pouco",
        Recusa::Cheio => "o destino está ocupado (transferências ou pedidos a mais) — tenta daqui a pouco",
        Recusa::Desconhecida => "o destino já não estava à espera — envia de novo",
        Recusa::Cancelado => "cancelado no destino",
        Recusa::NaoGravou => "o destino não conseguiu gravar o ficheiro — tem espaço?",
        Recusa::Mudou => "o que já tinha chegado ao destino mudou — envia de novo",
        Recusa::NaoConfere => "um bloco chegou estragado ao destino — envia de novo",
        Recusa::ForaDeOrdem => "o destino esperava outro bloco — envia de novo",
        Recusa::Caiu => "a ligação ao destino caiu — podes tentar enviar de novo",
        Recusa::Calou => "o destino deu o envio por parado — podes tentar enviar de novo",
        Recusa::Interno => "falhou do lado do destino",
        Recusa::Revogado => "este aparelho foi revogado pela família do destino",
        Recusa::JaEmFamilia => "esse aparelho já está numa família",
        Recusa::Desconhecido => "o destino recusou por um motivo que esta versão não conhece — atualiza a app",
    }
}

/// Para registar uma recusa como erro: mostra-se como quem recebe a diz.
impl std::fmt::Display for Recusa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(para_quem_recebe(*self))
    }
}

impl std::error::Error for Recusa {}

// Falhas de quem envia, antes de haver resposta do destino.
pub const SEM_LIGACAO: &str = "não consegui ligar-me ao destino — está aberto e na mesma rede?";
pub const DEMOROU: &str = "o destino demorou demasiado a responder";
pub const LIGACAO_TERMINOU: &str = "a ligação ao destino terminou — podes tentar enviar de novo";
pub const ACEITE_INVALIDO: &str =
    "o destino respondeu com uma aceitação que não confere com o ficheiro — não se enviou nada";
pub const PAROU: &str = "o destino deixou de responder — podes tentar enviar de novo";

#[cfg(test)]
mod tests {
    use super::*;

    /// Os nomes no fio são para sempre: este teste parte se algum mudar.
    #[test]
    fn os_codigos_no_fio_nao_mudam() {
        let todos = [
            (Recusa::VersaoDiferente, "versao_diferente"),
            (Recusa::AssinaturaInvalida, "assinatura_invalida"),
            (Recusa::NaoEParaMim, "nao_e_para_mim"),
            (Recusa::ManifestoInvalido, "manifesto_invalido"),
            (Recusa::PorAceitar, "por_aceitar"),
            (Recusa::Ocupado, "ocupado"),
            (Recusa::Cheio, "cheio"),
            (Recusa::Desconhecida, "desconhecida"),
            (Recusa::Cancelado, "cancelado"),
            (Recusa::NaoGravou, "nao_gravou"),
            (Recusa::Mudou, "mudou"),
            (Recusa::NaoConfere, "nao_confere"),
            (Recusa::ForaDeOrdem, "fora_de_ordem"),
            (Recusa::Caiu, "caiu"),
            (Recusa::Calou, "calou"),
            (Recusa::Interno, "interno"),
            (Recusa::Revogado, "revogado"),
            (Recusa::JaEmFamilia, "ja_em_familia"),
        ];
        for (r, nome) in todos {
            assert_eq!(serde_json::to_value(r).unwrap(), nome);
            assert_eq!(serde_json::from_value::<Recusa>(nome.into()).unwrap(), r);
            assert!(!para_quem_recebe(r).is_empty() && !para_quem_envia(r).is_empty());
        }
        // Um código de uma versão mais nova não rebenta: fica «desconhecido».
        assert_eq!(serde_json::from_value::<Recusa>("de_amanha".into()).unwrap(), Recusa::Desconhecido);
    }
}
