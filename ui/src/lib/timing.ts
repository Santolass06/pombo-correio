export function every(ms: number, tick: () => void): () => void {
  const id = setInterval(tick, ms);
  return () => clearInterval(id);
}

export type Slot = { arm: (ms: number, fire: () => void) => void; disarm: () => void };

export function slot(): Slot {
  let id: ReturnType<typeof setTimeout> | undefined;
  const disarm = () => {
    clearTimeout(id);
    id = undefined;
  };
  return {
    arm(ms, fire) {
      disarm();
      id = setTimeout(() => {
        id = undefined;
        fire();
      }, ms);
    },
    disarm,
  };
}
