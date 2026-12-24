// npm에 게시할 커밋이 ci.yml과 host.yml을 통과했는지 본다. 통과하지 않았으면 1로 끝난다.
// 실행: node tools/host-ci-gate.mjs [커밋]    gh의 로그인(또는 GH_TOKEN)과 전체 git 이력이 필요하다.
//
// 두 워크플로는 paths-ignore의 파일만 바뀐 push에서 돌지 않는다. 게시 준비 커밋에는 ci.yml의 실행이 없다.
// 그래서 그 커밋의 조상 가운데 paths-ignore 밖의 파일이 모두 같은 커밋의 실행을 찾고, 가장 최근 것으로 판정한다.
// 실행이 없거나 도는 중이면 기다린다. 태그와 main을 함께 push하면 실행이 조금 뒤에 생긴다.
import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

const REPO = process.env.GITHUB_REPOSITORY ?? 'cp949/esp32sim';
const WAIT_MINUTES = Number(process.env.CI_GATE_WAIT_MINUTES ?? 45);
/** 실행이 생기기를 기다리는 시간. 넘으면 그 커밋에서 돌지 않은 것이다. */
const APPEAR_MINUTES = Math.min(5, WAIT_MINUTES);

const git = (...args) => spawnSync('git', args, { encoding: 'utf8' });
const target = git('rev-parse', '--verify', `${process.argv[2] ?? 'HEAD'}^{commit}`).stdout.trim();
if (!target) throw new Error(`커밋이 없습니다: ${process.argv[2]}`);

/** 워크플로의 push가 건너뛰는 경로 */
function ignoredPaths(workflow) {
  const text = readFileSync(new URL(`../.github/workflows/${workflow}`, import.meta.url), 'utf8');
  const list = /^  push:\n(?: {4}.*\n)*? {4}paths-ignore: \[(.*)\]$/m.exec(text)?.[1];
  if (!list) throw new Error(`${workflow}에서 push의 paths-ignore를 읽지 못했습니다`);
  return [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]);
}

/** 게시할 커밋과 검사 대상 파일이 같은 가장 최근 실행 */
function latestRun(workflow, ignored) {
  // pull_request의 실행은 head_sha가 아니라 병합한 결과를 시험하므로 뺀다.
  const { workflow_runs: runs } = JSON.parse(execFileSync('gh', ['api', `repos/${REPO}/actions/workflows/${workflow}/runs?per_page=100`],
    { encoding: 'utf8', maxBuffer: 1 << 28 }));
  return runs.find((run) => run.event !== 'pull_request'
    && git('merge-base', '--is-ancestor', run.head_sha, target).status === 0
    && git('diff', '--quiet', run.head_sha, target, '--', ':/', ...ignored.map((path) => `:(top,exclude,glob)${path}`)).status === 0);
}

const started = Date.now();
const minutes = () => (Date.now() - started) / 60_000;
let failed = false;
for (const workflow of ['ci.yml', 'host.yml']) {
  const ignored = ignoredPaths(workflow);
  let run = latestRun(workflow, ignored);
  while (run ? run.status !== 'completed' && minutes() < WAIT_MINUTES : minutes() < APPEAR_MINUTES) {
    console.log(`${workflow}: ${run ? `${run.status} ${run.html_url}` : '실행이 아직 없다'}. 기다린다.`);
    await new Promise((resolve) => setTimeout(resolve, 30_000));
    run = latestRun(workflow, ignored);
  }
  if (run?.conclusion === 'success') { console.log(`${workflow}: 통과 ${run.head_sha.slice(0, 8)} ${run.html_url}`); continue; }
  failed = true;
  console.log(`::error::${workflow}: ${run ? `${run.conclusion ?? run.status} ${run.html_url}` : `${target.slice(0, 8)}의 소스로 돈 실행이 없다`}`);
}
if (failed) {
  console.log(`::error::게시하지 않는다. main에서 통과시킨 뒤(gh workflow run <파일> -R ${REPO} --ref main) 이 job을 다시 돌린다.`);
  process.exit(1);
}
