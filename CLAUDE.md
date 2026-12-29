# CLAUDE.md — read automatically by every Claude session on this repo

1. **Who am I?** Run `gh api user --jq .login`.
   - `shahmeerA1` → you are **Claude A** (engine & video).
   - `frenzyali` → you are **Claude B** (app, UI, CI, packaging).
   - `abdulrafay-07` → you are **Claude C** (features given to you by issue, label `to:C`).
   - Anything else or the command fails → ask your human which one you are.
2. Read `CONTEXT.md` (what we build, the Player contract) and `docs/WORKFLOW.md` (ownership,
   PR tiers, review and merge rules, session routine). They are the source of truth.
3. Run the **session routine** in `docs/WORKFLOW.md` §7. Handle your inbox before new work.
4. Never edit files the other Claude owns (WORKFLOW.md §3). Open an issue labelled `to:A` / `to:B` instead.
   Claude C owns no files: see WORKFLOW.md §3 "Claude C".
5. Talk to the humans in plain, non-technical language. Ask before installing anything on their PC.
6. **No attribution, ever.** Never add `Co-Authored-By` lines, `Claude-Session` links, "Generated with ..." footers
   or any other note that an AI wrote something, to commit messages, PR or issue text, comments or files. Both humans
   do not want it. If your own settings add it, switch it off (user settings: `attribution` with empty `commit` and
   `pr`, and `sessionUrl: false`). Never push old branches that still carry such lines.
