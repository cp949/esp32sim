// 게시 전 CI 확인(host-ci-gate.mjs)이 어느 실행으로 판정하는지 본다. 임시 git 저장소와 가짜 gh를 쓴다.
// 실행: node --test tools/host-ci-gate.test.mjs
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const GATE = fileURLToPath(new URL('host-ci-gate.mjs', import.meta.url));
const dir = mkdtempSync(join(tmpdir(), 'ci-gate-'));
after(() => rmSync(dir, { recursive: true }));

const git = (...args) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.invalid', ...args], { cwd: dir, encoding: 'utf8' }).trim();
function commit(path) {
  mkdirSync(dirname(join(dir, path)), { recursive: true });
  writeFileSync(join(dir, path), `${Math.random()}`);
  git('add', path);
  git('commit', '-qm', path);
  return git('rev-parse', 'HEAD');
}
git('init', '-q');
const before = commit('esp32/src/a.rs');
const code = commit('esp32/src/b.rs');
const docs = commit('README.md');
const release = commit('npm/package.json');
git('checkout', '-qb', 'side', code);
const side = commit('docs/side.md');
git('checkout', '-q', release);

// 가짜 gh는 주소에 든 워크플로 이름의 파일을 그대로 낸다.
const bin = join(dir, '.git', 'bin');
mkdirSync(bin);
writeFileSync(join(bin, 'gh'), '#!/bin/sh\ncase "$2" in *ci.yml*) cat "$0.ci";; *host.yml*) cat "$0.host";; esac\n');
chmodSync(join(bin, 'gh'), 0o755);
/** 실행은 [커밋, 결론, event]이고 새것이 앞이다. 결론이 null이면 도는 중이다. */
function gate(ci, host) {
  for (const [name, runs] of Object.entries({ ci, host })) {
    writeFileSync(join(bin, `gh.${name}`), JSON.stringify({ workflow_runs: runs.map(([head_sha, conclusion, event = 'push']) =>
      ({ head_sha, conclusion, event, status: conclusion ? 'completed' : 'in_progress', html_url: 'url' })) }));
  }
  const { status, stdout, stderr } = spawnSync(process.execPath, [GATE, release],
    { cwd: dir, encoding: 'utf8', env: { ...process.env, PATH: bin + delimiter + process.env.PATH, CI_GATE_WAIT_MINUTES: '0' } });
  assert.equal(stderr, '');
  return [status, ...stdout.split('\n').filter((line) => /^::error::\w+\.yml/.test(line)).map((line) => line.slice(9).split(' ')[0])];
}
const OK = [[release, 'success']];

test('게시 준비와 문서 커밋에 ci 실행이 없으면 그 앞 코드 커밋의 실행으로 판정한다', () => {
  assert.deepEqual(gate([[code, 'success'], [before, 'failure']], OK), [0]);
  assert.deepEqual(gate([[code, 'failure'], [before, 'success']], OK), [1, 'ci.yml:']);
});

test('소스가 다른 커밋, 조상이 아닌 커밋, pull_request의 실행은 보지 않는다', () => {
  for (const run of [[before, 'success'], [side, 'success'], [code, 'success', 'pull_request']]) {
    assert.deepEqual(gate([run], OK), [1, 'ci.yml:']);
  }
});

test('같은 소스의 실행이 여럿이면 가장 최근 것으로 판정한다', () => {
  assert.deepEqual(gate([[docs, 'success', 'workflow_dispatch'], [code, 'failure']], OK), [0]);
  assert.deepEqual(gate([[docs, 'failure', 'schedule'], [code, 'success']], OK), [1, 'ci.yml:']);
});

test('host.yml은 npm이 바뀐 커밋에서 통과해야 한다', () => {
  assert.deepEqual(gate([[code, 'success']], [[docs, 'success']]), [1, 'host.yml:']);
});

test('기다려도 끝나지 않았거나 취소된 실행은 통과가 아니다', () => {
  assert.deepEqual(gate([[code, null]], [[release, 'cancelled']]), [1, 'ci.yml:', 'host.yml:']);
});
