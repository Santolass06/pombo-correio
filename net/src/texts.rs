//! The texts the network layer hands over for display, in one place.
//!
//! What crosses the network is the code ([`Rejection`]); each side picks the
//! text here. Translating (in S16) means adding a language to this file,
//! without touching the protocol or the rest of the code.

use crate::protocol::Rejection;

/// The text of a rejection for **the receiver**, who is the one who gave it.
pub fn for_receiver(r: Rejection) -> &'static str {
    match r {
        Rejection::DifferentVersion => "as duas apps são de versões diferentes — atualiza a mais antiga",
        Rejection::InvalidSignature => "a assinatura da oferta não confere",
        Rejection::NotForMe => "a oferta não era para este aparelho",
        Rejection::InvalidManifest => "a descrição do ficheiro chegou estragada",
        Rejection::NotYetAccepted => "um aparelho ainda por aceitar quis enviar",
        Rejection::Busy => "este ficheiro já está a ser recebido noutra ligação — tenta daqui a pouco",
        Rejection::Full => "há demasiadas transferências a decorrer — tenta daqui a pouco",
        Rejection::Unknown => "chegaram blocos de uma transferência que já não estava à espera",
        Rejection::Cancelled => "cancelado",
        Rejection::NotSaved => "não consegui gravar o ficheiro",
        Rejection::Changed => "o que já tinha chegado foi alterado ou apagado — envia de novo",
        Rejection::Mismatch => "chegou um bloco que não confere — tenta enviar de novo",
        Rejection::OutOfOrder => "os blocos não começaram onde deviam — tenta enviar de novo",
        Rejection::Dropped => "a ligação a quem enviava caiu — podes pedir de novo",
        Rejection::WentSilent => "quem enviava deixou de responder — podes pedir de novo",
        Rejection::Internal => "falhou do lado deste aparelho",
        Rejection::Revoked => "um aparelho revogado pela família quis enviar",
        Rejection::AlreadyInFamily => "chegou um convite, mas este aparelho já está numa família",
        Rejection::NotMember => "um aparelho que não é da família quis trocar a lista",
        Rejection::UnknownCode => "recusado",
    }
}

/// The text of a rejection for **the sender**, who got it from the
/// destination.
pub fn for_sender(r: Rejection) -> &'static str {
    match r {
        Rejection::DifferentVersion => "o destino tem uma versão diferente da app — atualiza a mais antiga",
        Rejection::InvalidSignature => "o destino não reconheceu a assinatura deste aparelho",
        Rejection::NotForMe => "o destino diz que a oferta não era para ele — confirma o endereço",
        Rejection::InvalidManifest => "o destino não conseguiu ler a descrição do ficheiro",
        Rejection::NotYetAccepted => "o destino ainda não aceitou este aparelho",
        Rejection::Busy => "o destino já está a receber este ficheiro noutra ligação — tenta daqui a pouco",
        Rejection::Full => "o destino está ocupado (transferências ou pedidos a mais) — tenta daqui a pouco",
        Rejection::Unknown => "o destino já não estava à espera — envia de novo",
        Rejection::Cancelled => "cancelado no destino",
        Rejection::NotSaved => "o destino não conseguiu gravar o ficheiro — tem espaço?",
        Rejection::Changed => "o que já tinha chegado ao destino mudou — envia de novo",
        Rejection::Mismatch => "um bloco chegou estragado ao destino — envia de novo",
        Rejection::OutOfOrder => "o destino esperava outro bloco — envia de novo",
        Rejection::Dropped => "a ligação ao destino caiu — podes tentar enviar de novo",
        Rejection::WentSilent => "o destino deu o envio por parado — podes tentar enviar de novo",
        Rejection::Internal => "falhou do lado do destino",
        Rejection::Revoked => "este aparelho foi revogado pela família do destino",
        Rejection::AlreadyInFamily => "esse aparelho já está numa família",
        Rejection::NotMember => "esse aparelho não reconhece este como membro da família",
        Rejection::UnknownCode => "o destino recusou por um motivo que esta versão não conhece — atualiza a app",
    }
}

/// To log a rejection as an error: shown as the receiver says it.
impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(for_receiver(*self))
    }
}

impl std::error::Error for Rejection {}

// Sender failures, before there is a reply from the destination.
pub const NO_CONNECTION: &str = "não consegui ligar-me ao destino — está aberto e na mesma rede?";
pub const TOOK: &str = "o destino demorou demasiado a responder";
pub const CONNECTION_ENDED: &str = "a ligação ao destino terminou — podes tentar enviar de novo";
pub const INVALID_ACCEPTANCE: &str =
    "o destino respondeu com uma aceitação que não confere com o ficheiro — não se enviou nada";
pub const STOPPED: &str = "o destino deixou de responder — podes tentar enviar de novo";

#[cfg(test)]
mod tests {
    use super::*;

    /// Names on the wire are forever: this test breaks if any changes.
    #[test]
    fn the_codes_on_the_wire_do_not_change() {
        let everyone = [
            (Rejection::DifferentVersion, "different_version"),
            (Rejection::InvalidSignature, "invalid_signature"),
            (Rejection::NotForMe, "not_for_me"),
            (Rejection::InvalidManifest, "invalid_manifest"),
            (Rejection::NotYetAccepted, "not_yet_accepted"),
            (Rejection::Busy, "busy"),
            (Rejection::Full, "full"),
            (Rejection::Unknown, "unknown"),
            (Rejection::Cancelled, "cancelled"),
            (Rejection::NotSaved, "not_saved"),
            (Rejection::Changed, "changed"),
            (Rejection::Mismatch, "mismatch"),
            (Rejection::OutOfOrder, "out_of_order"),
            (Rejection::Dropped, "dropped"),
            (Rejection::WentSilent, "went_silent"),
            (Rejection::Internal, "internal"),
            (Rejection::Revoked, "revoked"),
            (Rejection::AlreadyInFamily, "already_in_family"),
            (Rejection::NotMember, "not_member"),
        ];
        for (r, name) in everyone {
            assert_eq!(serde_json::to_value(r).unwrap(), name);
            assert_eq!(serde_json::from_value::<Rejection>(name.into()).unwrap(), r);
            assert!(!for_receiver(r).is_empty() && !for_sender(r).is_empty());
        }
        // A code from a newer version does not crash: it stays "unknown".
        assert_eq!(serde_json::from_value::<Rejection>("from_tomorrow".into()).unwrap(), Rejection::UnknownCode);
    }
}
