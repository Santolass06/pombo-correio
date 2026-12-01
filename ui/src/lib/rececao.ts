// O estado da receção chega por dois caminhos: um acontecimento, se a janela já
// estiver a ouvir, e a resposta à pergunta feita ao arrancar.

export type Rececao =
  | { estado: "a_arrancar" }
  | { estado: "a_escuta"; porta: number; anunciado: boolean }
  | { estado: "falhou"; erro: string };

/** O estado só avança: uma resposta atrasada não apaga o que já se soube. */
export function juntar(atual: Rececao, nova: Rececao): Rececao {
  return nova.estado === "a_arrancar" ? atual : nova;
}
