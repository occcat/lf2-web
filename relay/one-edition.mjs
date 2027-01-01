// For the scripts that play real matches: a player who has the files of one edition only.
import {copyFileSync, mkdirSync, mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';

// A folder with nothing but `edition` from `assets`, and next to it one for what comes from others.
export function onlyHas(assets, edition) {
  const root = mkdtempSync(path.join(tmpdir(), 'lf2-files-')), own = path.join(root, 'own');
  for (const folder of ['manifests', 'guests']) {
    mkdirSync(path.join(own, folder), {recursive: true});
    copyFileSync(path.join(assets, folder, edition + '.json'), path.join(own, folder, edition + '.json'));
  }
  symlinkSync(path.resolve(assets, 'cas'), path.join(own, 'cas'), 'junction');
  return {
    args: ['--assets', own, '--borrowed', path.join(root, 'borrowed'), '--room-fetch'],
    borrowed: path.join(root, 'borrowed'),
    // Files that are still open cannot be removed at once on Windows.
    remove: () => rmSync(root, {recursive: true, force: true, maxRetries: 10, retryDelay: 200}),
  };
}
