// Os textos dos ecrãs de confiança, num só sítio.
//
// Os dos ecrãs mais antigos ainda estão no componente; os novos nascem aqui,
// para a tradução (no S16) ser acrescentar uma língua a este ficheiro.

export const textos = {
  confirmar: {
    titulo: (nome: string) => `Confirmar «${nome}»`,
    corpo:
      "Ainda nada foi enviado. Compara este número com o que aparece nas Definições do " +
      "outro aparelho, frente a frente ou ao telefone:",
    mudouTitulo: (nome: string) => `Atenção: «${nome}» mudou`,
    mudouCorpo:
      "Este nome já tinha sido confirmado com outro número. Ou a app foi reinstalada " +
      "nesse aparelho, ou outro aparelho está a fazer-se passar por ele. Não envies sem comparar.",
    nao: "Não enviar",
    sim: "São iguais — enviar",
  },
  pedido: {
    titulo: (nome: string, ficheiro: string, tamanho: string) =>
      `«${nome}» quer enviar-te «${ficheiro}» (${tamanho})`,
    corpo:
      "Aceitar este aparelho? Nada foi recebido. Compara este número com o que aparece no " +
      "outro aparelho, frente a frente ou ao telefone:",
    nao: "Agora não",
    sim: "Aceitar",
    aceite: "Aceite. Pede para enviarem de novo.",
  },
  aEspera: {
    titulo: (nome: string) => `À espera de que «${nome}» aceite este aparelho`,
    corpo:
      "Ainda nada foi enviado. Do outro lado aparece um pedido com este número, que deve ser igual:",
    nao: "Desistir",
    sim: "Já aceitou — tentar de novo",
  },
};
