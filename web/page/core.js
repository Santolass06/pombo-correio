const ANSWERS = ['done', 'incomplete', 'newer', 'not-a-pin', 'damaged', 'out-of-order'];

export class Refused extends Error {
  constructor(why) {
    super(why);
    this.why = why;
  }
}

export async function start(bytes) {
  let memory;
  const page = {
    random(to, len) {
      for (let at = 0; at < len; at += 65536) {
        crypto.getRandomValues(new Uint8Array(memory.buffer, to + at, Math.min(65536, len - at)));
      }
    },
  };
  const { instance } = await WebAssembly.instantiate(bytes, { page });
  const core = instance.exports;
  memory = core.memory;

  const ask = (step, given, ...more) => {
    const to = core.input(given.length);
    new Uint8Array(memory.buffer, to, given.length).set(given);
    const answer = ANSWERS[core[step](...more)];
    if (answer !== 'done') throw new Refused(answer);
    return new Uint8Array(memory.buffer, core.output(), core.output_len()).slice();
  };
  const text = (t) => new TextEncoder().encode(t);
  const json = (b) => JSON.parse(new TextDecoder().decode(b));

  return {
    openLink: (link) => json(ask('open_link', text(link))),
    claim: (pin) => ask('claim', text(pin)),
    manifest: (sealed) => json(ask('manifest', sealed)),
    chunk: (index, sealed) => ask('chunk', sealed, index),
  };
}
