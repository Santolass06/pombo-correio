import type { Code, Created, FamilyView, Who } from "./api";

export const view: FamilyView = {
  "invitations": [
    {
      "admin": "a",
      "family": "0",
      "fingerprint": "0",
      "name": "n",
      "safety_number": "1",
      "updated": 1
    }
  ],
  "panel": {
    "admins": [
      {
        "key": "0",
        "name": "Me",
        "this_one": true
      }
    ],
    "code_for_relay": "0",
    "days_left": 90,
    "expired": false,
    "family": "0",
    "i_administer": true,
    "i_may_let_in": true,
    "i_may_suspend": true,
    "log": [
      {
        "action": "enroll",
        "author": "Me",
        "target": "Me",
        "when": 0
      },
      {
        "action": "appoint",
        "author": null,
        "target": "Me",
        "when": 0
      }
    ],
    "log_total": 2,
    "members": [
      {
        "admin_of": "Me",
        "fingerprint": "0",
        "let_in_by": null,
        "name": "Me",
        "suspended": null,
        "this_one": true
      }
    ],
    "members_suspend": true,
    "members_total": 1,
    "relay": null,
    "requests": [],
    "revoked": [
      {
        "admin_of": "Me",
        "fingerprint": "0",
        "let_in_by": null,
        "name": "Me",
        "suspended": null,
        "this_one": true
      }
    ],
    "revoked_total": 0,
    "standby": [
      {
        "key": "0",
        "name": "Me",
        "this_one": true
      }
    ],
    "unknown": false,
    "validity": 90
  },
  "problem": "p"
};

export const code: Code = {
  "ask": [
    1,
    2
  ],
  "groups": [
    "ABCDE"
  ]
};

export const who: Who = {
  "name": "n",
  "safety_number": "1"
};

export const created: Created = {
  "notice": null,
  "view": {
    "invitations": [],
    "panel": null,
    "problem": null
  }
};
