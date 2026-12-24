import { deviceWords } from "./portuguese.ts";

export type DeviceKind = "phone" | "tablet" | "computer" | "device";

const WORDS: [DeviceKind, string[]][] = [
  ["tablet", ["ipad", "pad", "tab", "tablet"]],
  ["computer", ["laptop", "notebook", "desktop", "macbook", "imac", "pc", "thinkpad", ...deviceWords.computer]],
  ["phone", ["iphone", "phone", "pixel", "galaxy", "oneplus", "xiaomi", "redmi", "nokia", "motorola", "huawei", "honor", ...deviceWords.phone]],
];

export function kindOf(name: string): DeviceKind {
  const said = name.normalize("NFC").toLowerCase().split(/[^\p{L}\p{N}]+/u);
  return WORDS.find(([, words]) => said.some((word) => words.includes(word)))?.[0] ?? "device";
}
