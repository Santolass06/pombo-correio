# Working rules

The rules for every session, with the reasoning. The operational summary is in [AGENTS.md](../AGENTS.md); the pitfalls, in [pitfalls.md](pitfalls.md).

## Workflow

1. Work is split into **sprints**. Each sprint ends in something that runs and
   can be tested, not in half-written code.
2. **Commits per coherent unit**, not only at the end of the sprint. A sprint
   is days; a single giant commit makes `git bisect` useless.
3. End of sprint: green tests, the sprint file updated, and a **tag**
   `sprint-N` marking the boundary. Then `scripts/clean.sh`, so that old
   builds and test leftovers do not pile up (owner, 2026-12-22: they had
   taken over 300 GB). **Branches and continuous integration
   (decided on 2026-12-01):** each feature on its own branch, merged into
   `main` as it gets ready, after being tested locally as well as possible.
   Continuous integration runs only at the end of the sprint, on request, and
   must pass before the tag: it costs time and has limits. Accepted
   consequence: a mistake that only shows on another system is found at the
   end of the sprint. Dependency alerts are reviewed in each sprint's detail
   session and updated on a branch; Dependabot only warns, it opens no pull
   requests.
4. The `plan/` folder is the **single** source of truth for the plan. It is
   updated as the work goes: what was done, what was found, what was decided
   to change. The original plan in `~/.claude/plans/` is dead.
5. **Manual implementation, without delegating to weaker models.** Each
   subagent starts cold and derives the context again, which here costs more,
   not less. Delegating pays off in mechanical, parallel work (the same
   pattern in dozens of files); this project is protocol and encryption, where
   mistakes are silent and pass the tests a weaker model would write.
   Reconsider if genuinely mechanical fan-out shows up. **Review (decided on
   2026-11-30):** at the end of each block of work the project owner has an
   agent review the diff and hands back the report; each finding is checked
   in the code and fixed. Opus acts as adviser. Push only after asking.
6. **Implementation on the local machine, not in the web/remote
   environment.** The sprints' code is written, run, tested and committed on a
   local machine. The remote environment is ephemeral, has no route to the
   test devices and is recycled when idle: it is only for planning and
   reviewing. It is not a preference: S3's criterion (validate on the local
   network and between x86-64 and ARM64) is impossible from the remote one.
7. Every piece of non-trivial logic leaves **a test that fails if the logic
   breaks**. No frameworks and no suites per function.

8. **Design before implementing, for whatever involves two parties,
   protocol, state or timing.** How the thing works, the **happy path and the
   failure paths**, is written in the sprint file, at length and with code
   snippets if they help, before coding, and adapted to whatever is found. It
   is not for everything: a trivial local fix does without it. It is for
   whatever has two ends. The question that **must** be answered in the
   design: *what does each side observe, and when?*. Skipping it is what made
   cancellation be born broken: the notice went over the connection that was
   being cut, which tracing the flow would have shown in a second.

9. **A one-line pre-mortem for any protocol change:** *if this connection
   dies now, what does each side conclude?*. Cheap, and it catches designs
   that depend on the connection surviving whatever is killing it.

10. **Be honest about where something was proven.** Every claim of "done"
    says *where* it was checked, and **loopback, a debug build, or a single
    machine do not count as proof of distributed behaviour or of real
    performance**. "Logic checked on loopback" and "validated between
    machines" are different states; swapping them was the root of several
    problems in this phase (speed, a device listing itself, cancellation), all
    of which only showed on real hardware after being called done. A sprint
    with a distributed end only closes with validation on real machines, as
    S3 already requires.

11. **No platform left behind.** The closing criterion of each feature has one
    line per platform: validated, or impossible and why. «Builds in continuous
    integration» is not «validated». A validation that cannot happen yet is a
    debt, not a silence: a row in the sprint's closing table (platform, debt,
    the sprint that pays it), carried to the next sprint until it is paid.

12. **One thing at a time**, complete (core, interface, CLI, test,
    documentation, validation) before the next.

13. **New screens are born ready for S16:** shared styles and components,
    elements named for the screen reader, usable by keyboard, text that
    accepts being enlarged.

14. **Fix with a check, not with prose** (experience from 2026-12-06, from
    Lauren Tan's talk «All Code Is Slop (Except Mine)»). A mistake that already
    happened, caught by whoever is working or pointed out in a review, is
    locked first in the code (an API that does not let it be written), then in
    a check (a test, a guard in `scripts/guards.py`, a step of a run). Prose
    ([pitfalls.md](pitfalls.md), memories, comments) only for what needs
    judgment. With agents, the code is the memory: a patch in the repository
    is copied as a pattern, and prose does not stop the next change. So:
    - **the code has no comments.** A reason goes into a name, a test, the
      message of a lint (`clippy.toml`) or the `reason` of an `#[expect(...)]`.
      Only `// SAFETY:` stays, beside an `unsafe`. Scripts explain themselves
      in their `--help` text or docstrings. Guards: `comments` and
      `script_comments` in `scripts/guards.py`;
    - **a family of mistakes that comes back becomes an API or a lint:**
      files are read only through `core::regular`, the limit's token is handed
      back only with `AcceptedWork`, cancellation is awaited with
      `Cancel::cancelled` instead of polled with timers, never a fixed `sleep`
      (banned by clippy, and in tests by the guard), and in the interface
      timers and `$effect` live only in `ui/src/lib/timing.ts`;
    - **clean up the old examples** the next agent would copy, right after
      adding the lint;
    - **layers point downwards** (`core` knows no network or interface, `net`
      and `cli` know no app, the web interface reaches Rust only through
      `invoke`), checked by `crossed_layers`;
    - **read proof, not code.** A change ends with proof that it does what it
      says: a test that fails without it, the app driven (`scripts/app.py`,
      `scripts/drive.py`, a screenshot), the map [features.md](features.md)
      updated, and before merging a branch the mutants of what it changed
      (`scripts/test.sh --mutation main`; a survivor is code no test watches).
      State shared between two ends gets a drawing a test reads
      ([statechart.md](statechart.md)) or a TLA+ model ([tla/](tla/README.md));
      the numbers a person feels are compared with `scripts/metrics.py`;
    - **a Lean proof where it is worth it** (decided 2026-12-10): pure logic
      with an algebraic or bounded claim (merge, ordering, codes, resume
      arithmetic) gets a proof in [proofs/](../proofs/README.md), tied to the
      code by a differential test. The proof is written when the piece
      changes; the end of each major sprint (S7, S8, …, not S7b or S7c) is a
      gate where every proof and its differential test pass
      (`scripts/lean.sh`).

---

## Nothing personal in the repository

The repository is public. Files, commit messages and releases carry no names
of people, relatives, their devices, the home, the network, addresses or
machine names. Those are noted outside the repository.

## Language

**Everything in the repository is in English** (decided on 2026-12-09):
identifiers, file names, the protocol on the wire, the names on disk, the
bridge (IPC), the terminal's commands, options, help and output, the
interface, error messages, test names and data, commit messages from the
S7c merge (`07a205a`, 2026-12-10) on, and the development documents
(`AGENTS.md`, `plan/`). The S7c history up to that merge, which describes the
Portuguese it fixed, stays as it was written. The
old data folder and file names (`identidade`, `familia`, ...) stay only where
they are read for compatibility. The `portuguese` guard in
`scripts/guards.py` keeps Portuguese from coming back. The conversation with
the project owner stays in Portuguese.

## Continuous integration: the commands

Only at the end of the sprint (rule 3), by hand, and it must pass before the
tag: `gh workflow run tests --ref main` and `gh workflow run codeql.yml --ref main`
(with the `.yml`: the bare name collides with GitHub's own analysis). A
workflow can only be triggered if the file already exists on `main`. Do not
trigger it for small changes.
