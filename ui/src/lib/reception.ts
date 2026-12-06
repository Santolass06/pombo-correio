export type Reception =
  | { state: "starting" }
  | { state: "listening"; port: number; announced: boolean }
  | { state: "failed"; error: string };

export function merge(current: Reception, fresh: Reception): Reception {
  return fresh.state === "starting" ? current : fresh;
}
