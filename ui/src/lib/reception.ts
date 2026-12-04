// The reception state arrives by two paths: an event, if the window is
// already listening, and the answer to the question asked on starting.

export type Reception =
  | { estado: "a_arrancar" }
  | { estado: "a_escuta"; porta: number; anunciado: boolean }
  | { estado: "falhou"; erro: string };

/** The state only moves forward: a late answer does not erase what is already known. */
export function merge(current: Reception, fresh: Reception): Reception {
  return fresh.estado === "a_arrancar" ? current : fresh;
}
