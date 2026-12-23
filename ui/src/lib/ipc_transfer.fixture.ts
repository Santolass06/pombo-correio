import type { Event, Me, Neighbor, Reception, SharedItem } from "./api";

export const me: Me = {
  "name": "n",
  "notices": [
    "a"
  ],
  "safety_number": "1"
};

export const neighbor: Neighbor = {
  "address": "e",
  "away": false,
  "fingerprint": "p",
  "member": "m",
  "name": "n"
};

export const shared: SharedItem = {
  "name": "n",
  "uri": "content://x"
};

export const starting: Reception = {
  "state": "starting"
};

export const listening: Reception = {
  "announced": false,
  "port": 1,
  "state": "listening"
};

export const failed: Reception = {
  "error": "e",
  "state": "failed"
};

export const events: Event[] = [
  {
    "announced": true,
    "kind": "reception",
    "port": 53318,
    "state": "listening"
  },
  {
    "file": "f",
    "from": "d",
    "id": "i",
    "key": "k",
    "kind": "offer",
    "outgoing": false,
    "previous_name": null,
    "resume": 0,
    "safety_number": "1",
    "size": 1,
    "total": 1
  },
  {
    "changed": false,
    "key": "k",
    "kind": "to_confirm",
    "name": "n",
    "safety_number": "1"
  },
  {
    "key": "k",
    "kind": "awaiting_acceptance",
    "my_number": "1",
    "name": "n"
  },
  {
    "file": "f",
    "fingerprint": "p",
    "kind": "request",
    "name": "n",
    "safety_number": "1",
    "size": 1
  },
  {
    "file": "f",
    "key": "k",
    "kind": "on_mobile_data",
    "name": "n",
    "size": 1
  },
  {
    "file": "f",
    "id": "i",
    "kind": "asked",
    "name": "n",
    "size": 1
  },
  {
    "id": "i",
    "kind": "ask_ended"
  },
  {
    "file": "f",
    "key": "k",
    "kind": "awaiting_answer"
  },
  {
    "kind": "destination",
    "name": "n",
    "safety_number": "1"
  },
  {
    "bytes": 3,
    "bytes_per_sec": 4.5,
    "done": 1,
    "key": "k",
    "kind": "progress",
    "total": 2
  },
  {
    "can_open": false,
    "key": "k",
    "kind": "received",
    "path": "c"
  },
  {
    "key": "k",
    "kind": "sent"
  },
  {
    "kind": "through_relay"
  },
  {
    "file": "f",
    "key": "k",
    "kind": "waiting"
  },
  {
    "done": 2,
    "key": "k",
    "kind": "part_kept",
    "part": 1,
    "parts": 3,
    "total": 6
  },
  {
    "key": "k",
    "kind": "kept"
  },
  {
    "key": "k",
    "kind": "cancelled"
  },
  {
    "error": "e",
    "key": "k",
    "kind": "failed"
  },
  {
    "kind": "invitation",
    "name": "n"
  },
  {
    "kind": "family"
  },
  {
    "kind": "update"
  },
  {
    "about": "wants_to_send",
    "file": "f",
    "from": "n",
    "kind": "notice"
  },
  {
    "kind": "alert",
    "text": "t"
  }
];
