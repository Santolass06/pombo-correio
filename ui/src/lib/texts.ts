import { ownName, portuguese, sentences } from "./portuguese.ts";

export const english = {
  openReceived: "Open",
  close: "Close",
  cancel: "Cancel",
  identityUnreadable: {
    title: "This device's identity cannot be read.",
    body:
      "Nothing was deleted and no new identity was made, because the safety number would change. " +
      "Restore the identity file from a copy, or delete it to start again as a new device, then open the app again.",
  },
  notReceiving: "This device is not receiving.",
  send: {
    pick: "What do you want to send?",
    files: (n: number) => `${n} files`,
    where: "Choose where to send.",
    here: "Send here",
    file: "Send file",
    talkingTo: (name: string) => `Talking to ${name}`,
  },
  transfer: {
    mail: "There is mail for you",
    none: "No pigeon on its way",
    noneBody: "What you send and what you receive shows up here.",
    first: "Choose who to send to",
    status: {
      running: "Running", waiting: "Waiting", kept: "Kept", done: "Done", cancelled: "Cancelled", failed: "Failed",
    },
    left: (seconds: number) =>
      seconds < 60 ? "Less than a minute left" : seconds < 5400 ? `About ${Math.round(seconds / 60)} min left` : `About ${Math.round(seconds / 3600)} h left`,
    resumed: "Resumed: the earlier progress was kept",
    renamed: (name: string) => `This device used to be called «${name}»`,
    cancelled: "Cancelled: what already arrived is kept",
    waiting: "Neither the device nor the relay answers, or the file is large and only mobile data is on: it goes by itself when that changes.",
    awaitingAnswer: "Waiting for them to say yes on the other device: then it goes by itself.",
    collected: "The other device collected it from the relay",
    partKept: (part: number, parts: number) =>
      `Part ${part} of ${parts} is at the relay: keep this device on until the rest is collected`,
    kept: "Kept at the relay: this device may be switched off",
    throughRelay: "It does not answer on this network: leaving it at the family's relay",
  },
  guests: {
    title: "Someone without the app",
    body: "Makes a link that opens in a browser. It gives the file once, within 24 hours, up to 2 GB.",
    noRelay: "It needs the family's relay, a computer at home that keeps the file until it is collected.",
    seeRelay: "See My family",
    pin: { title: "Ask for a PIN too", body: "You tell it by another way than the link." },
    make: "Make a link",
    making: (percent: number) => `Leaving the file at the relay: ${percent}%`,
    copy: "Copy link",
    copied: "Link copied",
    notCopied: "It could not be copied: select the link and copy it",
    link: (file: string) => `Link to «${file}»`,
    yourPin: "PIN, shown only now:",
    withPin: "with a PIN",
    left: (seconds: number) => (seconds < 5400 ? `Ends in ${Math.max(1, Math.round(seconds / 60))} min` : `Ends in ${Math.round(seconds / 3600)} h`),
    opened: "Opened, not collected yet",
    notOpened: "Not opened yet",
    notWhole: "The file did not reach the relay whole: cancel this link and make another",
    ended: {
      collected: "Collected. If it was not the person you gave it to, the link leaked",
      expired: "Ended without being collected",
      too_many_tries: "Ended: too many wrong PINs",
      served_too_much: "Ended: it was downloaded too many times without finishing",
    },
    remove: "Remove",
  },
  away: "Away: the relay keeps it",
  near: "Within reach",
  back: "Back",
  confirm: {
    title: (name: string) => `Confirm «${name}»`,
    body:
      "Nothing was sent yet. Compare this number with the one in the other device's Settings, " +
      "face to face or on the phone:",
    changedTitle: (name: string) => `Warning: «${name}» changed`,
    changedBody:
      "This name was already confirmed with another number. Either the app was reinstalled " +
      "on that device, or another device is pretending to be it. Do not send without comparing.",
    no: "Do not send",
    yes: "They match: send",
  },
  replaced: {
    same: "They match: it is the same device, reinstalled",
    sameOf: (number: string) => `They match: it is the one that had the number ${number}, reinstalled`,
    another: "They match: it is another device with that name",
    old: "If it was reinstalled, its old number stops counting here.",
  },
  asked: {
    title: (name: string, file: string, size: string) => `«${name}» wants to send you «${file}» (${size})`,
    body: "Nothing was received yet.",
    no: "No",
    yesForAWhile: "Yes, for ten minutes",
    yes: "Receive",
  },
  update: {
    title: (version: string) => `Pombo-Correio ${version} is out`,
    later: "Later",
    install: "Install",
    downloading: "Downloading...",
    waiting: "It waits for the files that are moving, then the app closes and opens again.",
    bySystem: "This app was put here by the system or by hand: update it the same way.",
  },
  notice: {
    arrived: "A file arrived",
    wantsToSend: (name: string) => `«${name}» wants to send you a file`,
    mayLead: (name: string) => `«${name}» may come to lead the family`,
    mayLeadBody: "Open the app to see it. An admin can stop it.",
  },
  tabs: { send: "Send", files: "Files", settings: "Settings" },
  myFamily: { title: "My family", body: "The devices that trust each other, and who leads them." },
  nearby: {
    who: "Who is it for?",
    pick: "Press a nest and choose the file.",
    empty: "The dovecote is still empty",
    setUpFamily: "Set up my family",
    addDevice: "Add a device",
    title: "On this network",
    search: "Search",
    searching: "Searching...",
    noneBody: "Open Pombo-Correio on another device, on the same network. It shows up here by itself.",
  },
  mobileData: {
    title: (file: string, size: string) => `Send «${file}» (${size}) over mobile data?`,
    body: (name: string) => `This device is not on Wi-Fi. Nothing was sent to «${name}» yet.`,
    no: "Do not send",
    yes: "Send anyway",
  },
  setup: {
    title: "Welcome",
    name: "What is your name? (optional)",
    nameBody: "Others see it beside the name of this device.",
    summary: "This is how it will work:",
    asks: "Every file is asked about before it arrives, even from your family.",
    downloads: "What arrives goes to the Downloads folder.",
    folder: (name: string) => `What arrives goes to ${name}.`,
    mobile: "On mobile data, a file of 100 MB or more asks first.",
    notices: "A notice tells you when somebody wants to send a file, and when one arrives.",
    updates: "Once a day it asks GitHub if there is a newer version, and GitHub sees the address of this computer.",
    seen: "Devices on the same network see the name of this one.",
    later: "Everything can be changed later in Settings.",
    use: "Use these",
    customise: "Customise",
  },
  settings: {
    large: {
      title: "Large text",
      body: "Makes everything in the app bigger.",
    },
    language: {
      title: "Language",
      system: "The system's",
    },
    theme: { title: "Theme", system: "The system's", light: "Light", dark: "Dark" },
    groups: { you: "You and the family", receiving: "Receiving", app: "This app" },
    number: {
      title: "Safety number",
      body: "It confirms, on the phone, that they really are talking to you.",
    },
    reception: {
      title: "Reception",
      listening: (port: number) => `Listening on port ${port}.`,
      announced: "Visible on the local network.",
      notAnnounced: "Not announced on the network: the others have to type the address.",
      stopped: (why: string) => `Stopped: ${why}`,
      starting: "Starting...",
    },
    name: {
      title: "Your name",
      body: "Others see it beside the name of this device. Your family is told when it changes.",
      shown: (name: string) => `Others see «${name}».`,
    },
    simple: {
      title: "Receive without asking",
      body: "Files from the devices you choose here arrive by themselves. It can only be turned on here, on this device.",
      choose: "Choose at least one device:",
      nobody: "No device is known yet. It shows up here after joining your family, or after you accept a file from it.",
      from: (name: string) => `Receive from «${name}» without asking`,
    },
    hidden: {
      title: "Hide from strangers",
      body: "On this network, only your family sees this device. To anyone else it has no name.",
    },
    mobile: {
      title: "Use mobile data without asking",
      body: "While this is off, a file of 100 MB or more asks first, when sending and when receiving.",
    },
    notices: {
      title: "Notices",
      body: "A notice when somebody wants to send a file, and when one arrives, while the app is not in front.",
    },
    keep: {
      title: "Receive with the app closed",
      body: "The app goes on receiving after you swipe it away. It uses a little more battery.",
    },
    look: {
      title: "Look for updates",
      body: "Once a day it asks GitHub if there is a newer version. GitHub sees the address of this computer.",
    },
    install: {
      title: "Install updates without asking",
      body: "When no file is moving, the app closes and opens again.",
    },
    folder: {
      title: "Where files are kept",
      usual: "In the Downloads folder.",
      chosen: (name: string) => `In ${name}. If it cannot be reached, the app keeps the file and says where.`,
      choose: "Choose a folder",
      reset: "Use Downloads",
    },
    storage: {
      title: "Space the app takes",
      total: (size: string) => `${size} on this device, without the files already in their folder.`,
      unfinished: (size: string) => `${size} of that are files that stopped halfway. Without them, a file sent again starts from the beginning.`,
      nothing: "There is nothing to clear.",
      clear: "Delete unfinished files",
    },
    blocked: {
      title: "Block a device",
      body: "Nothing it sends is received, even if it belongs to the family. It is told that you did not want the file.",
      nobody: "No device is known yet.",
      block: "Block",
      unblock: "Unblock",
    },
    member: "Family",
  },
  request: {
    title: (name: string, file: string, size: string) =>
      `«${name}» wants to send you «${file}» (${size})`,
    body:
      "Accept this device? Nothing was received. Compare this number with the one shown on the " +
      "other device, face to face or on the phone:",
    no: "Not now",
    yes: "Accept",
    accepted: "Accepted. Ask them to send again.",
  },
  look: "See",
  waiting: {
    title: (name: string) => `Waiting for «${name}» to accept this device`,
    body:
      "Nothing was sent yet. The other side shows a request with this number, which should match:",
    no: "Give up",
    yes: "It accepted: try again",
  },
  family: {
    tab: "Family",
    problem: "Family needs attention",
    noFamily: {
      title: "No family yet",
      body:
        "In a family, the devices at home accept each other: the number is compared once, " +
        "when each device is enrolled, not for every pair. Whoever creates it becomes admin, and gets a " +
        "code to keep on paper: it is the root, which recovers the family if this device is lost.",
      create: "Create family",
    },
    code: {
      title: "Write this code on paper",
      body:
        "It is the family root. Keep the paper somewhere safe: whoever has it controls the family, and " +
        "without it a lost admin device cannot be recovered. Do not take a photo of it.",
      written: "I wrote it down",
    },
    confirm: {
      title: "Check that it was copied right",
      group: (n: number) => `Group ${n}`,
      button: "Confirm",
    },
    file: {
      title: "Also in an encrypted file? (optional)",
      body:
        "A file with the root, protected by a password. It is a second copy, on a USB stick " +
        "or on another device. If you choose it, the app asks where to save it.",
      want: "Also save it in a file",
      suggested: "Suggested password (you can use another):",
      password: "Password",
      repeat: "Again",
      different: "The two are not the same.",
      create: "Create family",
      creating: "Creating...",
    },
    giveUp: "Give up",
    validity: {
      title: "List validity",
      remaining: (d: number) => `Valid for ${d} more ${d === 1 ? "day" : "days"} on this device.`,
      expired:
        "Expired on this device: members are no longer accepted (revocations still apply). " +
        "It applies again when a new act from an admin arrives: an admin device only has to " +
        "open the app and exchange the list with this one.",
      soon: (d: number) =>
        `No admin device has been seen for a while, and the family stops working in ${d} ${d === 1 ? "day" : "days"}. Open the app on an admin's device; without one, the substitute or the root can help.`,
      neverExpires: "Does not expire.",
      neverWarning:
        "Without a validity, a device that never receives a revocation keeps accepting the revoked one: " +
        "revocation then depends on the devices exchanging lists.",
      option: (d: number | null) => (d === null ? "Never" : `${d} days`),
    },
    relay: {
      title: "Relay",
      none: "None: a file only goes when both devices are on, on the same network.",
      inUse: (address: string) => `At ${address}. It keeps, sealed, what is sent to a member that is off.`,
      admit: "On the computer that runs the relay, admit this family once with:",
      setUp: "How to set up a relay",
      steps: [
        "Choose a computer at home that is always on, such as a Raspberry Pi, and copy the pombo-relay program to it.",
        "Start it with the command below. It shows its address and its number.",
        "Write that address here, press Check, and compare the number.",
        "To use it away from home, open TCP port 53912 in your router and forward it to that computer. The devices then " +
          "find the home by themselves, even when its address changes. Each device must reach the relay once at home first.",
      ],
      rented:
        "If your internet provider gives you no address of your own (CGNAT), or your upload is slow, run the same program on a " +
        "rented server instead. It holds no key: it sees sizes, times and addresses, never names of files or what is in them.",
      address: "Relay address",
      example: "192.168.1.5:53912, or relay.example.org:53912",
      check: "Check",
      compare: (address: string) => `Compare this number with the one pombo-relay shows at ${address}:`,
      equal: "They match: use it",
      stop: "Stop using it",
    },
    admins: "Admins",
    standby: "In reserve (joins when one of the three leaves)",
    onlyRootRemoves:
      "A request takes effect after 48 h unless the admin named cancels it; that admin can cancel it at any " +
      "time. Against its will, only the root removes.",
    thisDevice: "this device",
    requests: "Requests",
    promotion: (author: string, name: string) => `${author} is making ${name} an admin`,
    naming: (author: string, name: string, days: number) =>
      `${author} named ${name} the substitute, with ${days} days to wait`,
    takingOver: (name: string) => `${name}, the substitute, asked to take over because the admins are gone`,
    asksToLead: (name: string) => `${name} asks to be an admin.`,
    leading: {
      title: "If the admin is gone",
      none: "There is no substitute. If the only admin device is lost, only the root on paper recovers the family.",
      named: (name: string, days: number) =>
        `${name} is the substitute. If it asks to take over, the admins have ${days} days to stop it.`,
      mine: (days: number) =>
        `This device is the substitute. If the admins are gone, ask to take over: it becomes admin in ${days} days unless one of them stops it.`,
      days: "Days the substitute waits",
      ask: "Ask to be an admin",
      askNote: "An admin decides, and can make this device an admin or the substitute.",
      promote: "Make admin (48 h)",
      substitute: "Make substitute",
      remove: "Have no substitute",
      takeOver: "The admins are gone: take over",
      handOver: "Hand over now",
      handOverWithRoot: "Hand over now (with the root)",
      stop: "Stop it",
    },
    request: (author: string, name: string) => `${author} asked to remove ${name}`,
    hoursLeft: (h: number) => `applies in ${h} h, unless someone cancels`,
    alreadyValid: "already applies on this device",
    noLongerApplies: "no longer applies (the one who asked or the admin named left in the meantime)",
    cancelled: "cancelled",
    members: "Members",
    membersCut: (n: number, total: number) => `Showing ${n} of ${total} members.`,
    revokeByName: "Revoke another, by name or by the start of the fingerprint:",
    revokedCut: (n: number) => `… and ${n} more.`,
    unknown:
      "No member recognises this device: it may be an invitation from an old copy of the list. " +
      "Ask an admin for a new invitation, or leave this family.",
    leave: "Leave the family",
    leaveConfirm: "Leave? (the file is kept)",
    administers: (admin: string) => `administers «${admin}»`,
    revokedAdministers: (name: string, admin: string) =>
      `${name} was revoked but keeps the key of «${admin}»: remove it under Admins.`,
    revoked: "Revoked",
    letInBy: (name: string) =>
      `Let in by ${name}. Until an admin approves it, it stays only while ${name} does, and for its first 48 h it cannot suspend or let others in.`,
    suspended: "suspended",
    suspendedBy: (names: (string | null)[], since: string) =>
      `Suspended on ${since} by ${names.map((n) => n ?? "the root").join(", ")}: nothing is sent to it or received from it.`,
    thisSuspended: "This device is suspended. Whoever suspended it, an admin or the root can lift that.",
    membersSuspend: "Any member can suspend a device",
    membersSuspendNote:
      "Useful when a device is lost and no admin is near. Turning this off lifts what members had suspended.",
    logTitle: "Log",
    logCut: (n: number, total: number) => `The ${n} most recent of ${total}.`,
    repair: "Repair (keeps a copy of the file as it is)",
    repaired: (copy: string) => `Repaired. The file as it was is in ${copy}.`,
    actions: {
      requestRemoval: "Request removal",
      removeNow: "Remove now (with the root)",
      cancel: "Cancel",
      cancelWithRoot: "Cancel (with the root)",
      revoke: "Revoke",
      revokeConfirm: (name: string) => `Revoke ${name} for good?`,
      approve: "Approve",
      suspend: "Suspend",
      lift: "Lift the suspension",
      liftWithRoot: "Lift (with the root)",
      revokeNote:
        "Revoking a device does not remove an admin: the admin key is a different one, removed with «Remove».",
      revokeAdmin: (admin: string) =>
        `This device keeps the key of «${admin}». Revoking it does not remove that: also remove «${admin}» under Admins.`,
      appointThis: "Make this device an admin (with the root)",
    },
    invitation: {
      title: (name: string) => `${name} invited this device to the family`,
      from: (adminName: string, family: string, list: string) =>
        `Family ${family}, invitation from admin «${adminName}», list of ${list}.`,
      fromMember: (family: string, list: string) =>
        `Family ${family}, invitation from a member, list of ${list}. For 48 h this device has limits, unless an admin approves it.`,
      body: "Compare this number with the one that device shows. Only accept if it matches.",
      accept: "It matches: join",
      reject: "Refuse",
    },
    enroll: {
      title: "Enroll a device",
      body:
        "Choose the device. It must have the app open, and it gets an invitation to accept on its side.",
      asMember:
        "With no admin near, you can let a device of the family in. It has limits for 48 h, unless an admin approves it.",
      none: "No device in sight on the local network.",
      compare: (name: string) => `Compare this number with the one ${name} shows in Settings:`,
      equal: "It matches: enroll",
      invited: (name: string) => `${name} was enrolled. The invitation still has to be accepted on that device.`,
    },
    others:
      "Changes apply at once on this device. The others learn about them when they receive the list.",
    root: {
      title: "The family root",
      paper: "Paper code",
      file: "Encrypted file",
      code: "The 14 groups (spaces and hyphens as you like)",
      choose: "Choose the file",
      chosen: "File chosen: it belongs to this family.",
      password: "File password",
      continue: "Continue",
      opening: "Opening (it takes a while, on purpose)...",
    },
    log: {
      root: "the root",
      appoint: (q: string, a: string) => `${q} appointed ${a} as admin`,
      enroll: (q: string, a: string) => `${q} enrolled ${a}`,
      revoke: (q: string, a: string) => `${q} revoked ${a}`,
      validity: (q: string, d: string) => `${q} changed the validity to ${d} days`,
      neverExpires: (q: string) => `${q} made the list never expire`,
      relay: (q: string, a: string) => `${q} chose the relay at ${a}`,
      noRelay: (q: string) => `${q} stopped using a relay`,
      remove: (q: string, a: string) => `${q} removed ${a} as admin`,
      requestRemoval: (q: string, a: string) => `${q} asked to remove ${a}`,
      cancelRemoval: (q: string, a: string) => `${q} cancelled the request against ${a}`,
      membersSuspend: (q: string) => `${q} let members suspend devices`,
      onlyAdminsSuspend: (q: string) => `${q} left suspending devices to admins`,
      promote: (q: string, a: string) => `${q} is making ${a} an admin`,
      substitute: (q: string, a: string) => `${q} named ${a} the substitute`,
      noSubstitute: (q: string) => `${q} left the family without a substitute`,
      takeOver: (a: string) => `${a}, the substitute, asked to take over`,
      handOver: (q: string, a: string) => `${q} handed over to ${a}, the substitute`,
      unknown: (q: string) => `${q} signed an act this version does not know`,
    },
  },
};

export type Catalogue = typeof english;
export type Language = "system" | "english" | "portuguese";

export const texts: Catalogue = { ...english };
export const LANGUAGES: Language[] = ["system", "english", "portuguese"];

let inPortuguese = false;

export function speak(chosen: Language, system: string): "en" | "pt-PT" {
  inPortuguese = chosen === "portuguese" || (chosen === "system" && /^pt\b/i.test(system));
  Object.assign(texts, inPortuguese ? portuguese : english);
  return inPortuguese ? "pt-PT" : "en";
}

export const languageName = (l: Language) =>
  l === "system" ? texts.settings.language.system : l === "english" ? "English" : ownName;

const PATTERNS = Object.entries(sentences)
  .filter(([english]) => english.includes("{}"))
  .sort(([a], [b]) => b.length - a.length)
  .map(([english, said]) => {
    const parts = english.split("{}").map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
    return { shape: new RegExp(`^${parts.join("([\\s\\S]+?)")}$`), said };
  });

export function said(sentence: string): string {
  if (!inPortuguese) return sentence;
  const whole = sentences[sentence];
  if (whole) return whole;
  for (let at = sentence.indexOf(": "); at > 0; at = sentence.indexOf(": ", at + 1)) {
    const context = sentences[sentence.slice(0, at)];
    if (context) return `${context}: ${said(sentence.slice(at + 2))}`;
  }
  for (const { shape, said: translated } of PATTERNS) {
    const found = shape.exec(sentence);
    if (!found) continue;
    let next = 1;
    return translated.replace(/\{\}/g, () => said(found[next++]));
  }
  return sentence;
}
