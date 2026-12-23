import type { SettingsView, Storage } from "./api";

export const settings: SettingsView = {
  "folder": null,
  "hidden": false,
  "keep_receiving": false,
  "language": "system",
  "mobile_data": false,
  "notices": true,
  "people": [
    {
      "blocked": false,
      "fingerprint": "a",
      "member": true,
      "name": "Ana",
      "without_asking": false
    },
    {
      "blocked": false,
      "fingerprint": "b",
      "member": false,
      "name": "Rui",
      "without_asking": false
    }
  ],
  "person": "",
  "shown_as": "laptop",
  "simple_mode": true
};

export const storage: Storage = {
  "total": 2,
  "unfinished": 1
};
