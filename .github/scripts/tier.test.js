const test = require('node:test');
const assert = require('node:assert');
const { A, B, classify, classifyRelease, gate, approvedBy } = require('./tier.js');
const f = (filename, patch = '') => ({ filename, patch });
const rev = (login, state, commit_id) => ({ user: { login }, state, commit_id });

test('B touching A-owned files fails the guard', () => {
  const r = classify({ files: [f('crates/player/src/video/x.rs')], author: B, branch: 'b/x' });
  assert.equal(r.problems.length, 1);
});
test('branch prefix must match author', () => {
  const r = classify({ files: [f('crates/app/src/main.rs')], author: B, branch: 'a/x' });
  assert.equal(r.problems.length, 1);
});
test('own code is tier 1', () => {
  assert.equal(classify({ files: [f('crates/app/src/ui/mod.rs')], author: B, branch: 'b/x' }).tier, 1);
});
test('status only is tier 0', () => {
  assert.equal(classify({ files: [f('docs/status/claude-b.md')], author: B, branch: 'b/x' }).tier, 0);
});
test('workflows, root Cargo, crate Cargo are tier 2', () => {
  for (const p of ['.github/workflows/ci.yml', 'Cargo.lock', 'crates/app/Cargo.toml', 'deny.toml'])
    assert.equal(classify({ files: [f(p)], author: B, branch: 'b/x' }).tier, 2, p);
});
test('pub change in any player file is tier 2, private change is tier 1', () => {
  const pub = f('crates/player/src/video/mod.rs', '@@\n+pub fn leak() {}\n');
  const priv = f('crates/player/src/video/mod.rs', '@@\n+fn helper() {}\n+pub(crate) fn x() {}\n');
  assert.equal(classify({ files: [pub], author: A, branch: 'a/x' }).tier, 2);
  assert.equal(classify({ files: [priv], author: A, branch: 'a/x' }).tier, 1);
});
test('a player file without a patch (huge diff) is tier 2', () => {
  assert.equal(classify({ files: [{ filename: 'crates/player/src/video/mod.rs' }], author: A, branch: 'a/x' }).tier, 2);
});
test('build scripts and toolchain files are tier 2', () => {
  for (const p of ['crates/app/build.rs', '.cargo/config.toml', 'rust-toolchain.toml'])
    assert.equal(classify({ files: [f(p)], author: B, branch: 'b/x' }).tier, 2, p);
});
test('LICENSE and unknown authors are tier 3', () => {
  assert.equal(classify({ files: [f('LICENSE')], author: B, branch: 'b/x' }).tier, 3);
  assert.equal(classify({ files: [f('README.md')], author: 'mallory', branch: 'b/x' }).tier, 3);
});
test('a comment review after an approval does not hide the approval', () => {
  const rs = [rev(A, 'APPROVED', 'h1'), rev(A, 'COMMENTED', 'h1')];
  assert.ok(approvedBy(rs, A, 'h1'));
});
test('approval on an older commit does not count', () => {
  assert.ok(!approvedBy([rev(A, 'APPROVED', 'old')], A, 'new'));
});
test('changes requested after approval blocks', () => {
  assert.ok(!approvedBy([rev(A, 'APPROVED', 'h'), rev(A, 'CHANGES_REQUESTED', 'h')], A, 'h'));
});
test('tier 2 needs the OTHER claude, not the author', () => {
  const g = (rs) => gate({ tier: 2, guardOk: true, aiConclusion: null, reviews: rs, author: B, head: 'h' });
  assert.ok(g([rev(A, 'APPROVED', 'h')]).ok);
  assert.ok(!g([rev(B, 'APPROVED', 'h')]).ok);
});
test('tier 1 gate: success passes, failure blocks, neutral falls back, none waits', () => {
  const base = { tier: 1, guardOk: true, reviews: [], author: B, head: 'h' };
  assert.ok(gate({ ...base, aiConclusion: 'success' }).ok);
  assert.ok(!gate({ ...base, aiConclusion: 'failure', reviews: [rev(A, 'APPROVED', 'h')] }).ok);
  assert.ok(!gate({ ...base, aiConclusion: 'neutral' }).ok);
  assert.ok(gate({ ...base, aiConclusion: 'neutral', reviews: [rev(A, 'APPROVED', 'h')] }).ok);
  assert.ok(!gate({ ...base, aiConclusion: null }).ok);
});
test('tier 3 never passes, failed guard never passes', () => {
  assert.ok(!gate({ tier: 3, guardOk: true, aiConclusion: 'success', reviews: [], author: B, head: 'h' }).ok);
  assert.ok(!gate({ tier: 0, guardOk: false, aiConclusion: null, reviews: [], author: B, head: 'h' }).ok);
});
test('only our own dev branch can go into production', () => {
  const ok = { author: B, branch: 'dev', sameRepo: true };
  assert.deepEqual(classifyRelease(ok), { tier: 3, release: true, problems: [] });
  assert.equal(classifyRelease({ ...ok, author: A }).problems.length, 0);
  assert.equal(classifyRelease({ ...ok, branch: 'b/x' }).problems.length, 1);
  assert.equal(classifyRelease({ ...ok, sameRepo: false }).problems.length, 1);
  assert.equal(classifyRelease({ ...ok, author: 'mallory' }).problems.length, 1);
});
test('a release needs the other side, and says that a human must merge', () => {
  const g = (reviews) => gate({ tier: 3, release: true, guardOk: true, aiConclusion: null, reviews, author: B, head: 'h' });
  assert.ok(g([rev(A, 'APPROVED', 'h')]).ok);
  assert.ok(!g([rev(B, 'APPROVED', 'h')]).ok);
  assert.match(g([rev(A, 'APPROVED', 'h')]).message, /HUMAN must click merge/);
});
