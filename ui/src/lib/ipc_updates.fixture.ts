import type { UpdatesView } from "./api";

export const newer: UpdatesView = {
  "newer": {
    "installs": true,
    "notes": "n",
    "stage": "waiting",
    "version": "0.2.0"
  },
  "possible": true
};

export const none: UpdatesView = {
  "newer": null,
  "possible": false
};
