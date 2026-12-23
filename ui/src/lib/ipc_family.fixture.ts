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
    "asks": [
      {
        "fingerprint": "0",
        "name": "x"
      }
    ],
    "code_for_relay": "0",
    "days_left": 90,
    "expired": false,
    "expires_soon": false,
    "family": "0",
    "i_administer": true,
    "i_may_ask": false,
    "i_may_let_in": true,
    "i_may_suspend": true,
    "i_may_take_over": false,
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
        "let_in_by": "x",
        "name": "Me",
        "suspended": {
          "by": [
            null,
            "x"
          ],
          "can_lift": true,
          "since": 1
        },
        "this_one": true
      }
    ],
    "members_suspend": true,
    "members_total": 1,
    "relay": null,
    "requests": [
      {
        "against_me": false,
        "asked": "taking_over",
        "author": "x",
        "can_stop": true,
        "cancelled": false,
        "days": null,
        "hours_left": 1,
        "id": "0",
        "name": "x",
        "not_applicable": false,
        "target_admin": "0"
      }
    ],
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
    "substitute": {
      "days": 7,
      "name": "x",
      "this_one": false
    },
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
