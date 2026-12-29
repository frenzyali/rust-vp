// Pure decision logic for the ownership guard, PR tiers and merge gate (docs/WORKFLOW.md §5).
// No GitHub calls here, so it can be unit-tested (`node --test .github/scripts`).
const A = 'shahmeerA1'; // Claude A's account
const B = 'frenzyali';               // Claude B's account
const C = 'abdulrafay-07';           // Claude C's account: no folder of its own, see WORKFLOW §3

const A_OWN = [/^crates\/player\//, /^docs\/status\/claude-a\.md$/];
const B_OWN = [/^crates\/app\//, /^assets\//, /^installer\//, /^\.github\//,
               /^README\.md$/, /^docs\/status\/claude-b\.md$/];
// The release branch: only `dev` is merged into it, and that publishes a release (WORKFLOW §11).
const RELEASE_BASE = 'production';
const RELEASE_HEAD = 'dev';

const T0 = [/^docs\/status\//, /^docs\/decisions\//, /^README\.md$/];
const T2 = [/^Cargo\.(toml|lock)$/, /^CONTEXT\.md$/, /^CLAUDE\.md$/, /^\.gitignore$/,
            /^docs\/WORKFLOW\.md$/, /^\.github\//, /^deny\.toml$/, /^crates\/[^/]+\/Cargo\.toml$/,
            /^crates\/player\/src\/lib\.rs$/,
            // run code on every build:
            /^crates\/[^/]+\/build\.rs$/, /^\.cargo\//, /^rust-toolchain/];
const T3 = [/^LICENSE/, /^installer\//];
const any = (res, f) => res.some(r => r.test(f));

// A changed `pub` item anywhere in the player crate is a contract change (tier 2),
// even if it is re-exported from lib.rs. Interim for `cargo public-api` (WORKFLOW §5).
// GitHub omits `patch` for very large diffs: then we cannot see, so treat it as a contract change.
const touchesPlayerApi = f =>
  /^crates\/player\/src\//.test(f.filename) &&
  (f.patch == null || /^[+-]\s*pub\s/m.test(f.patch));

/** files: [{filename, patch?}] */
function classify({ files, author, branch }) {
  const problems = [];
  if (author === C) return classifyC({ files, branch });
  const mine = author === A ? A_OWN : author === B ? B_OWN : null;
  const other = author === A ? B_OWN : A_OWN;
  if (!mine) problems.push(`PR author ${author} is not one of the three Claude accounts (tier 3).`);
  const prefix = author === A ? 'a/' : 'b/';
  if (mine && !branch.startsWith(prefix))
    problems.push(`Branch ${branch} must start with ${prefix} for author ${author}.`);
  for (const f of files)
    if (mine && any(other, f.filename) && !any(mine, f.filename))
      problems.push(`${f.filename} belongs to the other Claude. Open an issue (to:A / to:B) instead.`);
  let tier = 1;
  if (files.length && files.every(f => any(T0, f.filename))) tier = 0;
  if (files.some(f => any(T2, f.filename) || touchesPlayerApi(f))) tier = 2;
  if (files.some(f => any(T3, f.filename)) || !mine) tier = 3;
  return { tier, problems };
}

/** Claude C works on the features it was given, in either crate. So every PR is at least tier 2, and the
 *  owner of each part it touches must approve. */
function classifyC({ files, branch }) {
  const problems = [];
  if (!branch.startsWith('c/')) problems.push(`Branch ${branch} must start with c/ for author ${C}.`);
  const approvers = new Set();
  for (const f of files)
    for (const name of [f.filename, f.previous_filename].filter(Boolean)) {
      if (/^docs\/status\/claude-[ab]\.md$/.test(name))
        problems.push(`${name} is another Claude's log.`);
      approvers.add(any(A_OWN, name) ? A : B);
    }
  const tier = files.some(f => any(T3, f.filename)) ? 3 : 2;
  return { tier, problems, approvers: [...approvers] };
}

/** A pull request into the release branch. Its changes were judged one by one on their way into `dev`,
 *  so only the branches matter here. sameRepo: the head branch is in this repo, not in a fork. */
function classifyRelease({ author, branch, sameRepo }) {
  const problems = [];
  if (![A, B].includes(author)) problems.push(`PR author ${author} is not one of the two Claude accounts.`);
  if (branch !== RELEASE_HEAD || !sameRepo)
    problems.push(`Only this repository's ${RELEASE_HEAD} branch can be merged into ${RELEASE_BASE}.`);
  return { tier: 3, release: true, problems };
}

/** reviews: GitHub review objects; ignore COMMENTED/PENDING when finding a user's latest verdict. */
function approvedBy(reviews, login, head) {
  let latest = null;
  for (const r of reviews)
    if (r.user.login === login && !['COMMENTED', 'PENDING'].includes(r.state)) latest = r;
  return !!latest && latest.state === 'APPROVED' && latest.commit_id === head;
}

/** aiConclusion: 'success' | 'failure' | 'neutral' | null (no ai-review check on this commit yet) */
function gate({ tier, release = false, guardOk, aiConclusion, reviews, author, head, approvers }) {
  if (!guardOk) return { ok: false, message: 'ownership-guard did not pass.' };
  const otherClaude = author === A ? B : A;
  const approved = approvedBy(reviews, otherClaude, head);
  if (approvers && tier === 2) {
    const missing = approvers.filter(login => !approvedBy(reviews, login, head));
    return approvers.length && !missing.length ? { ok: true, message: `tier 2: approved by ${approvers.join(' and ')}.` }
      : { ok: false, message: `tier 2 needs an APPROVED review from ${missing.join(' and ')} on the current commit (${head.slice(0, 7)}).` };
  }
  // Merging this publishes a release, so the message must not read as a go for a Claude.
  const human = 'A HUMAN must click merge: that publishes a release.';
  if (release)
    return approved ? { ok: true, message: `tier 3 (release): approved by ${otherClaude}. ${human}` }
      : { ok: false, message: `tier 3 (release) needs an APPROVED review from ${otherClaude} on the current commit (${head.slice(0, 7)}). ${human}` };
  switch (tier) {
    case 0: return { ok: true, message: 'tier 0: nothing more required.' };
    case 3: return { ok: false, message: 'tier 3: a human must review and merge this by hand.' };
    case 2:
      return approved ? { ok: true, message: `tier 2: approved by ${otherClaude}.` }
        : { ok: false, message: `tier 2 needs an APPROVED review from ${otherClaude} on the current commit (${head.slice(0, 7)}).` };
    case 1:
      if (aiConclusion === 'success') return { ok: true, message: 'tier 1: ai-review passed on this commit.' };
      if (aiConclusion === 'neutral')
        return approved ? { ok: true, message: `tier 1: AI review unavailable, fell back to approval by ${otherClaude}.` }
          : { ok: false, message: `tier 1: AI review unavailable; needs approval from ${otherClaude} on the current commit.` };
      if (aiConclusion === 'failure') return { ok: false, message: 'tier 1: the AI review found blocking issues (see its comment).' };
      return { ok: false, message: 'tier 1: waiting for ai-review on the current commit.' };
    default: return { ok: false, message: `unknown tier ${tier}` };
  }
}

module.exports = { A, B, C, RELEASE_BASE, classify, classifyRelease, gate, approvedBy };
