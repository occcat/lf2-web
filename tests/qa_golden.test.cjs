const assert = require('node:assert/strict');
const test = require('node:test');
const {compare, recordedSuites} = require('../tools/qa_golden.cjs');

const golden = '# comment\na/one 10 x=1 y=2\na/one 20 x=3 y=4\nb/two 5 x=5\n';

test('accepts identical checkpoints, whatever the comments and line endings', () => {
  assert.deepEqual(compare(golden, golden.split('\n').slice(1).join('\n')), []);
  assert.deepEqual(compare(golden.replaceAll('\n', '\r\n'), golden), []);
});

test('names the first differing frame and values of each scene', () => {
  const problems = compare(golden, 'a/one 10 x=1 y=9\na/one 20 x=9 y=9\nb/two 5 x=6\n');
  assert.equal(problems.length, 2);
  assert.match(problems[0], /^a\/one: first mismatch at frame 10 in y\n/);
  assert.match(problems[1], /^b\/two: first mismatch at frame 5 in x\n/);
});

test('reports missing, extra and unknown checkpoints', () => {
  assert.deepEqual(compare(golden, 'a/one 10 x=1 y=2\nb/two 5 x=5\nb/two 6 x=5\nc/new 1 x=1\n'), [
    'a/one: checkpoint at frame 20 is missing',
    'b/two: 1 checkpoints are not recorded',
    'c/new: produced, but not recorded',
  ]);
  assert.equal(compare(golden, '').length, 2);
});

test('runs every synthetic suite', () => {
  const suites = recordedSuites();
  for (const suite of ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd', 'frames']) {
    assert.ok(suites.includes(suite), suite);
  }
  assert.ok(!suites.includes('real-assets'));
});
