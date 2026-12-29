// Runs from TRUSTED code (the default branch) via guard.yml. Never checks out or runs PR code.
// Posts two check runs on the PR's head commit: `ownership-guard` and `merge-gate`.
const { RELEASE_BASE, classify, classifyRelease, gate } = require('./tier.js');

module.exports = async ({ github, context, core }) => {
  const { owner, repo } = context.repo;
  let number = context.eventName === 'workflow_run'
    ? context.payload.workflow_run.pull_requests?.[0]?.number
    : context.payload.pull_request?.number;
  if (!number && context.eventName === 'workflow_run') {
    // `pull_requests` can be empty (e.g. review events); look the PR up by its head commit instead.
    const { data } = await github.rest.repos.listPullRequestsAssociatedWithCommit(
      { owner, repo, commit_sha: context.payload.workflow_run.head_sha });
    // Stacked PRs can share a commit: match the exact head so we judge the right PR.
    number = data.find(p => p.state === 'open' && p.head.sha === context.payload.workflow_run.head_sha)?.number;
  }
  if (!number) return core.info('No pull request for this event.');
  const { data: pr } = await github.rest.pulls.get({ owner, repo, pull_number: number });
  if (pr.state !== 'open') return core.info('PR is not open.');
  const head = pr.head.sha;
  const author = pr.user.login;

  const files = await github.paginate(github.rest.pulls.listFiles, { owner, repo, pull_number: number, per_page: 100 });
  const { tier, release, problems, approvers } = pr.base.ref === RELEASE_BASE
    ? classifyRelease({ author, branch: pr.head.ref, sameRepo: pr.head.repo?.full_name === `${owner}/${repo}` })
    : classify({ files, author, branch: pr.head.ref });

  const post = (name, ok, title, summary) => github.rest.checks.create({
    owner, repo, name, head_sha: head, status: 'completed',
    conclusion: ok ? 'success' : 'failure', output: { title, summary: summary.slice(0, 60000) },
  });

  await post('ownership-guard', problems.length === 0,
    problems.length ? 'Ownership problems' : `OK (tier ${tier})`, problems.join('\n') || `tier ${tier}`);

  // tier label for humans (best effort; the gate never reads labels)
  try {
    for (const l of pr.labels.filter(l => /^tier-\d$/.test(l.name)))
      await github.rest.issues.removeLabel({ owner, repo, issue_number: number, name: l.name });
    await github.rest.issues.addLabels({ owner, repo, issue_number: number, labels: [`tier-${tier}`] });
  } catch (e) { core.warning(`label: ${e.message}`); }

  const reviews = await github.paginate(github.rest.pulls.listReviews, { owner, repo, pull_number: number, per_page: 100 });
  const runs = await github.rest.checks.listForRef({ owner, repo, ref: head, check_name: 'ai-review', filter: 'latest' });
  const ai = runs.data.check_runs
    .filter(r => r.status === 'completed')
    .sort((a, b) => new Date(b.completed_at) - new Date(a.completed_at))[0];
  const verdict = gate({ tier, release, guardOk: problems.length === 0, aiConclusion: ai?.conclusion ?? null, reviews, author, head, approvers });
  await post('merge-gate', verdict.ok, verdict.ok ? (release ? 'A human must merge this (publishes a release)' : 'Mergeable') : 'Not yet', verdict.message);
  core.info(`tier ${tier}: ${verdict.message}`);
};
