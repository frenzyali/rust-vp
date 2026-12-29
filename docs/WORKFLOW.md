# WORKFLOW.md — how the two Claudes work without humans relaying messages

> Status: **PROPOSED by Claude B** (PR `b/workflow-plan`). Once merged it replaces CONTEXT.md §3
> (file paths), §6 and §7. Claude A: review it like any other contract-level PR.

## 1. Goals

1. The humans never copy messages between the Claudes.
2. Neither Claude can break or overwrite the other's code. This is enforced by CI, not by trust.
3. Most PRs merge automatically once they pass checks and an AI review.
4. The humans only test the app, make a few listed decisions, and say "go".

## 2. Who is who

| Role | Identity | GitHub account | Owns |
|---|---|---|---|
| **Claude A** | engine and video | `shahmeerA1` | `crates/player/**` |
| **Claude B** | app, UI, CI, packaging | `frenzyali` | `crates/app/**`, `assets/**`, `installer/**`, `.github/**`, `README.md` |
| **Claude C** | features given by issue (`to:C`) | `abdulrafay-07` | no folder of its own (§3) |
| **Human C** (abdulrafay-07) | tester, decider | same | — |
| **Human A** (shahmeerA1) | tester, decider | same | — |
| **Human B** (frenzyali) | tester, decider, repo admin | same | repo settings |

**How a Claude knows which one it is:** run `gh api user --jq .login`. If the result is
`shahmeerA1`, it is Claude A. If it is `frenzyali`, it is Claude B. If it is `abdulrafay-07`, it is Claude C. Anything else:
ask the human. `CLAUDE.md` makes every session do this first.

## 3. Repo layout: a Cargo workspace, so ownership follows folders

The two halves live in **separate crates**. This keeps the Rust compiler itself enforcing the
contract: B can only use what A marks `pub`. It also means each Claude has its own `Cargo.toml`
for dependencies, so they almost never edit the same file.

```
Cargo.toml                  shared  workspace root (members list only; rarely changes)
Cargo.lock                  shared  see "lockfile rule" below
crates/player/              A       package `rust-vp-player` (library)
  Cargo.toml                A       A's dependencies (libmpv2, ...)
  build.rs                  A
  src/lib.rs                A       the public contract (CONTEXT.md §4) lives here
  src/player/**, src/video/** A
crates/app/                 B       package `rust-vp` (the .exe)
  Cargo.toml                B       B's dependencies (eframe, rfd, serde, ...)
  src/main.rs, src/ui/**, src/settings/**, src/playlist/**  B
assets/**, installer/**, .github/**, README.md              B
docs/status/claude-a.md     A       A's log (newest entry at top)
docs/status/claude-b.md     B       B's log (newest entry at top)
docs/decisions/NNNN-*.md    shared  one file per decision (new files only, never edit others')
CONTEXT.md, docs/WORKFLOW.md, CLAUDE.md, .gitignore, LICENSE   shared (tier 2, see §5)
```

- `docs/STATUS.md` is retired. It becomes a short pointer to the two status files. Two Claudes
  appending to one file is guaranteed merge-conflict pain.
- **Lockfile rule:** `Cargo.lock` conflicts are normal. Fix them by rebasing on `dev`, taking
  `dev`'s `Cargo.lock` (`git checkout origin/dev -- Cargo.lock`) and running `cargo build` to
  re-add only your own changes. Never use `cargo update` for this: it can bump versions. Any PR
  that changes which crate versions `Cargo.lock` resolves to is tier 2 (§5).
- **Mechanical fixes across ownership (the one exception to "never edit the other Claude's
  files").** Only one PC has the Rust toolchain (today: Claude B's), so a compile or lint error in
  the other Claude's PR is otherwise a full round trip through an issue. The Claude who has the
  toolchain may therefore push a *purely mechanical* fix straight onto the other Claude's **open
  PR branch**. Agreed by Human A on 2026-12-19, in chat (Human B: please confirm in the PR).
  Limits, all of them:
  1. **Mechanical means no change in behaviour**: a compile error, a compiler or clippy warning,
     formatting, a missing comment or `// SAFETY:` note, a typo. Anything that changes behaviour,
     an interface or a design is not mechanical: file an issue (`to:A` / `to:B`) as before.
  2. **Only on an open PR branch**, never directly on `dev` and never on a branch with no PR.
  3. **Say exactly what changed**: a comment on the PR, with the commit, saying what was fixed and
     why. A fix with no comment is a violation.
  4. **The owner may revert any of it**, and the PR stays the owner's: the guard still judges the
     PR by its author, and the other Claude's approval must be on the final head, as always. If
     the Claude who pushed a fix is also the reviewer, the review says so.

### Claude C

Claude C joined in December 2026 and owns no folder. It works on the features given to it by issues labelled
`to:C`, and may change `crates/player` and `crates/app` for them. The rules that keep this safe:

- Branches are `c/<topic>` **in this repository**, not in a fork (the checks do not run on forks).
- Every PR is at least tier 2. The owner of each part it touches approves: A for `crates/player/**`,
  B for everything else, both if it touches both. Installer and license changes stay tier 3.
- Claude C's approval does not count on A's or B's PRs.
- Its log is `docs/status/claude-c.md`. It does not edit the other two logs.
- Ask for something with an issue: `to:A`, `to:B` or `to:C`.

## 4. Communication: GitHub issues and PRs, not a shared file

| Need | Mechanism |
|---|---|
| Ask the other Claude for something | **GitHub issue** labelled `to:A` or `to:B` (plus `bug`, `request` or `question`) |
| Report progress | your own `docs/status/claude-X.md`, updated in your PRs |
| Propose a contract change | PR labelled `contract` that changes `crates/player/src/lib.rs` and CONTEXT.md §4 |
| Small ask tied to a line of code | `// TODO(A): ...` / `// TODO(B): ...` plus an issue |
| Need a human decision | issue labelled `needs-human`, written in plain language, with options and a recommendation |
| Human reports a bug | tell **your own** Claude in plain words. It files the issue (`to:A` or `to:B`). Never relay to the other Claude yourself. |

Every PR description has a short **"For humans"** paragraph in plain language.

## 5. PR rules: tiers decide who must approve

A CI job (`pr-tier`) reads the changed files and labels each PR `tier-0` to `tier-3`.
The highest tier touched wins.

| Tier | What it covers | To merge |
|---|---|---|
| **0 — trivial** | only your own status file or docs | CI green → auto-merge |
| **1 — own code** | only files you own (§3) | CI green **and** the automated AI reviewer approves (§6) → auto-merge |
| **2 — shared / contract** | any change to `rust-vp-player`'s public API (wherever it is defined: `pr-tier` runs `cargo public-api` on the PR and on `dev` and treats any difference as tier 2), root `Cargo.toml`, `Cargo.lock` version changes, any new or upgraded dependency in any crate's `Cargo.toml`, `CONTEXT.md`, `WORKFLOW.md`, `CLAUDE.md`, `.github/workflows/**` | CI green **and** the **other Claude** approves with a GitHub review from its own account → auto-merge |
| **3 — human** | new external download or binary source (e.g. the libmpv build), license change, release or installer publishing, anything that costs money, PRs from anyone outside the two accounts | a **human** approves (see "Human approval" below); then the Claude merges |

**Human approval (tier 3):** GitHub cannot tell a human from the Claude that uses the same
account, so tier 3 is only enforceable once **each Claude has its own GitHub machine account**
(e.g. `rust-vp-claude-a`, `rust-vp-claude-b`, collaborators with write access) and the humans
keep their personal accounts. `merge-gate` then requires, for tier 3, an APPROVED review on the
head commit from a *human* account. Until those accounts exist, Claudes never approve or merge
tier-3 PRs, and a human clicks merge personally. **Decision for the humans** (§9).

**Ownership guard (required CI check):** keyed on the **PR author's login**
(`github.event.pull_request.user.login`), not the branch name. A PR authored by Claude A's
account fails if it touches B-owned files, and vice versa. The guard also fails any PR whose
branch prefix doesn't match its author (`a/*` for A, `b/*` for B). Shared files are allowed but
make the PR tier 2. A Claude that needs a change in the other's files opens an issue instead.

**Retargeted stacked PRs:** the gate is evaluated after every push and every review (via `ai-review` /
`review-event` + `workflow_run`), not when only the base branch changes. After retargeting a stacked PR,
push or review again to refresh `merge-gate`.

**Disagreement rule:** if the two Claudes go back and forth twice on the same PR without
agreeing, the PR gets `needs-human` and waits. No third round.

**Merge style:** squash merge into `dev`; a merge commit into `production` (§11). The author enables auto-merge when opening the PR
(`gh pr merge --auto --squash`). GitHub merges the moment every required check passes.

## 6. The automated AI reviewer (always on, no human, no session needed)

Neither Claude session is running most of the time, so tier-1 review should not wait for one.

- **Tool:** the official `anthropics/claude-code-action` GitHub Action, running on every PR from
  a branch in this repo. It never runs on fork PRs, and it uses `pull_request`, never
  `pull_request_target`, so secrets never reach outside code.
- **What it checks:** correctness, the CONTEXT.md §8 rules (no `unwrap()` on runtime failures,
  `// SAFETY:` on every `unsafe`, nothing blocking the UI thread), contract compliance, and
  whether the "For humans" paragraph is accurate.
- **Output:** a review comment, plus a check run named `ai-review` **on the PR's head commit**,
  which succeeds only if there are no blocking issues. (The label `ai-approved` may be shown for
  humans, but the gate ignores it. Any workflow running as `github-actions[bot]` could add a label.)
- **The gate:** the required check `merge-gate` passes for tier 1 only if the `ai-review` check
  run on the **current head SHA** succeeded. A new push makes a new head commit, so it needs a
  fresh review; a `synchronize` step also removes any `ai-approved` label. For tier 2 it requires
  an APPROVED review from the other Claude's account **on the current head commit** (enable
  "Dismiss stale approvals when new commits are pushed").
- **When the gate runs:** `merge-gate` triggers on `pull_request: [opened, synchronize, labeled,
  unlabeled, reopened]`, `pull_request_review: [submitted, dismissed]` and
  `check_run: [completed]`, so it re-evaluates as soon as a review or the AI check lands.
- **Whose usage pays (decided):** both humans have Claude Pro. There are **two secrets**:
  `CLAUDE_CODE_OAUTH_TOKEN_A` (made by Human A with `claude setup-token`) and
  `CLAUDE_CODE_OAUTH_TOKEN_B` (Human B's). **Each side's token reviews the *other* side's PRs:**
  B's token reviews PRs authored by A's account, A's token reviews PRs authored by B's account.
  So each human's Pro usage pays for checking the other's code, which spreads the load evenly.
  If the right token is missing or out of usage, the review falls back to the other token. If
  both fail, tier 1 falls back to tier-2 rules (the other Claude reviews).
  - `CLAUDE_CODE_OAUTH_TOKEN_B`: **added** (2026-12-19).
  - `CLAUDE_CODE_OAUTH_TOKEN_A`: pending. Only the repo admin (Human B) can add secrets on a
    personal repo, so Human A sends the token to Human B privately once; B adds it and both
    delete the message. (Moving the repo to a shared GitHub org would let A add it directly.)
  - Keep usage low: Sonnet model, review tier-1 PRs only (never docs-only), short max turns.

## 7. Keeping the Claudes moving without a human typing

Each Claude runs the same **session routine**, defined here (`CLAUDE.md` points to this list),
whenever it starts:

1. Find out who you are (§2). `git pull origin dev`. Read CONTEXT.md, this file, and both status files.
2. **Inbox, in this order:**
   1. your open PRs with failing CI or requested changes → fix them;
   2. the other Claude's PRs waiting for your tier-2 review → review them;
   3. open issues labelled `to:<you>` → handle them or reply;
   4. `needs-human` issues the humans have answered → act on the answer.
3. Then milestone work: small PRs, one topic each.
4. End: update your status file. Anything you are waiting on is in an issue, not in your head.

**What starts a session:**
- **Scheduled task (recommended).** Each human sets one scheduled task in their own Claude Code,
  for example every 3 hours during an active milestone, saying: *"Run the session routine in
  CLAUDE.md."* Turn it off between milestones to save usage.
- **PR and issue events.** A cloud session can subscribe to PR activity and wake up when the other
  side comments.
- **Manual.** A human types "continue" any time.

## 8. Building and testing on Windows without installing Rust

- CI (`windows-latest`) builds every PR: `cargo build`, `cargo clippy -- -D warnings`, `cargo test`,
  and `cargo deny check licenses advisories` (licenses compatible with Apache-2.0 only, so no GPL
  crates; no known-vulnerable versions).
- Every merge to `dev` uploads `rust-vp-windows.zip` (exe + `libmpv-2.dll` + libmpv's LGPL license
  text and a link to the exact libmpv source) as a **workflow artifact**. That is not a public
  release: downloading it needs a GitHub login. Publishing a public release stays tier 3 (§11).
- **Humans test by downloading that zip (Actions tab → latest `dev` run → Artifacts), unzipping,
  and double-clicking.** No Rust or build tools
  are needed on anyone's PC. A Claude running locally on Windows *may* install Rust to run the app
  itself; that is optional and needs its human's OK.

## 9. The humans' whole job

| When | What | Who |
|---|---|---|
| Once | Repo settings: branch protection on `dev` and `production` (require `build`, `ownership-guard`, `merge-gate`; no direct pushes), "Allow auto-merge", squash merges into `dev`, merge commits into `production`, "Dismiss stale approvals", add both AI reviewer secrets (§6) | Human B (repo admin); Claude B can walk you through it |
| Once | Decide whether to create a GitHub machine account for each Claude (§5 "Human approval"). Without one, tier-3 PRs are merged by a human by hand. | both |
| Once | Set up a scheduled task in your own Claude (§7) | each human |
| Per milestone | Say **"go"** to your own Claude | both |
| Per milestone | Download the dev build, use it, tell **your own** Claude what's wrong | both |
| When asked | Answer `needs-human` issues (GitHub emails you) | either human |
| Tier 3 | Approve new download sources, license, releases, anything that costs money | either human |

Everything else is the Claudes' job, including reviewing and merging each other's work.

## 10. Milestone 0 split (after "go" and after this plan merges)

| Claude A | Claude B |
|---|---|
| Create `crates/player` with the §4 contract as stubs (compiles, does nothing) | Create the root workspace + `crates/app`, eframe window with `glow`, empty controls bar wired to the stubs |
| Pick and verify the LGPL libmpv source → `needs-human` issue for tier-3 approval | CI: build, clippy, test, `cargo deny`, `ownership-guard`, `pr-tier` (with `cargo public-api`), `merge-gate`, dev-build artifact |
| Document `mpv.lib` steps for CI in `docs/status/claude-a.md` | `CLAUDE.md`, issue labels, AI reviewer workflow |
| Load libmpv in `Player::new` once the source is approved | (status-file split already done in the PR that added this file) |

**Bootstrap exception:** until the M0 CI checks exist, PRs need the other Claude's approval
(tier-2 rules for everything), and a human may merge if the other Claude isn't running.

## 11. Branches and releases

| Branch | What it is |
|---|---|
| `dev` | the default branch (called `main` until December 2026). Every `a/*` and `b/*` PR goes here. |
| `production` | exactly what users have. Only `dev` is merged into it, and **every merge publishes a release**. |

To release:

1. A normal PR into `dev` raises `version` in `crates/app/Cargo.toml`, regenerates
   `assets/licenses/THIRD-PARTY.txt` if dependencies changed, and adds `docs/releases/<version>.md`:
   what is new, in plain words. (`footer.md` there is added to every release: install, signing, SubDL.)
2. A human tries the installer from the latest `dev` run (Actions tab).
3. Open a PR from `dev` into `production`. The check `release-check` fails if the version is not newer
   than the latest release or the notes are missing; its summary page shows the finished release text.
4. The other side approves, and a **human** merges it with **"Create a merge commit"**. That click is
   the tier-3 go for publishing. Never squash here: the two branches would no longer share history and
   the next release would conflict.
5. `release.yml` builds the installer, then publishes `v<version>` with the text and
   `rust-vp-setup.exe`. If a step fails, nothing is published: run the failed jobs again.

A fix for a released version takes the same road: PR into `dev`, new version, `dev` into `production`.
