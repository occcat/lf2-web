// Takes pictures of what a player gets to see, in the real page and a real Chrome, and checks them.
// Usage: node tools/page_shots.cjs suite[,suite] --out dir [--editions ver1,ntsd] [--dist dir] [--assets dir]
//        [--jobs 5] [--only 1,7] [--qa target/qa/qa.wasm]
// `--assets` is where cas/ and manifests/ are, if not in --dist. `--only` limits the maps of `backgrounds`.
// The suites are in page_scenes.cjs and page_web_scenes.cjs. Findings are printed and never fail the command.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const {parseArgs} = require('node:util');
const zlib = require('node:zlib');
const checks = require('./page_checks.cjs');
const {parseObject, spritePoints} = require('./page_objects.cjs');
const {Browser, EDITIONS, serve} = require('./page_browser.cjs');

// What the data files of an edition say, read without the engine.
class GameData {
  constructor(assets, edition) {
    this.assets = assets;
    this.manifest = JSON.parse(fs.readFileSync(path.join(assets, 'manifests', edition + '.json'), 'utf8'));
    this.files = new Map(Object.entries(this.manifest.files).map(([name, file]) => [this.normal(name), file.url]));
    this.images = new Map();
    const list = this.read('data/data.txt').toString('latin1');
    this.backgrounds = [...list.matchAll(/id:\s*(\d+)\s+file:\s*(bg\S+)/g)]
      .map(([, id, file]) => ({id: Number(id), ...checks.parseBackground(checks.decodeData(this.read(file), 'layer'))}));
    this.objects = [...list.matchAll(/id:\s*(\d+)\s+type:\s*(\d+)\s+file:\s*(\S+)/g)]
      .map(([, id, type, file]) => ({id: Number(id), type: Number(type), file}));
    this.parsed = new Map();
    this.sprites = new Map();
  }

  normal(name) { return name.replaceAll('\\', '/').toLowerCase(); }

  read(name) {
    const url = this.files.get(this.normal(name));
    if (!url) return null;
    const bytes = fs.readFileSync(path.join(this.assets, url));
    return url.endsWith('.zst') ? zlib.zstdDecompressSync(bytes) : bytes;
  }

  image(name, keyed = false) {
    const key = name + keyed;
    if (!this.images.has(key)) {
      const bytes = this.read(name) || this.read('data/ui/' + name);
      this.images.set(key, bytes && checks.decodeBmp(bytes, keyed));
    }
    return this.images.get(key);
  }

  object(id) {
    if (!this.parsed.has(id)) {
      const file = this.objects.find(object => object.id === id)?.file;
      const bytes = file && this.read(file);
      this.parsed.set(id, bytes ? parseObject(checks.decodeData(bytes, '<frame>')) : null);
    }
    return this.parsed.get(id);
  }

  sprite(id, picture) {
    const key = id + ':' + picture;
    if (!this.sprites.has(key)) this.sprites.set(key, spritePoints(this.object(id), picture, path => this.image(path, true)));
    return this.sprites.get(key);
  }
}

// Collects the pictures and findings of one suite in one edition.
class Album {
  constructor(directory, suite, edition) {
    Object.assign(this, {directory: path.join(directory, suite, edition), suite, edition, shots: []});
    fs.rmSync(this.directory, {recursive: true, force: true});
    fs.mkdirSync(this.directory, {recursive: true});
  }

  add(name, image, findings = [], notes = {}) {
    const file = name.replace(/[^\w.-]+/g, '_') + '.png';
    fs.writeFileSync(path.join(this.directory, file), Buffer.isBuffer(image) ? image : checks.encodePng(image));
    this.shots.push({suite: this.suite, edition: this.edition, name, file, findings: findings.filter(Boolean), ...notes});
  }

  fail(name, message) {
    this.shots.push({suite: this.suite, edition: this.edition, name, file: null, findings: [message]});
  }

  // Something to know that is no mistake of the game.
  note(name, note) { this.shots.push({suite: this.suite, edition: this.edition, name, file: null, findings: [], note}); }

  // The game's own picture, together with the checks that every one of them has to pass.
  async game(page, name, findings = [], notes = {}) {
    const {wrong, image} = await page.picture();
    const flat = checks.flatness(image, [0, 0, checks.WIDTH, checks.HEIGHT]);
    this.add(name, image, [
      ...findings,
      wrong === null ? 'the GPU did not draw this picture' : wrong > 0 && `${wrong} pixels differ between GPU and CPU`,
      flat > 0.995 && 'the picture is blank',
    ], notes);
    if (wrong) this.add(name + ' (on screen)', await page.canvasShot());
    return image;
  }
}

// Which commits the served files were built from. A checkout may have moved on since then, so this goes by the note
// that tools/build_engine.py leaves, and only as long as the files are still the ones in the note.
function describeBuild(dist, qa) {
  const from = (file, note) => {
    const name = path.basename(file);
    let build;
    try { build = JSON.parse(fs.readFileSync(note, 'utf8'))[name]; } catch {}
    const sha256 = crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
    if (build?.sha256 !== sha256 || !build.commit) return {name, sha256, from: 'an unknown commit'};
    const {commit, main, changed} = build;
    const place = main === commit ? 'on main' : `not on main${main ? `, which it leaves at ${main.slice(0, 7)}` : ''}`;
    return {name, sha256, commit, main, changed, from: `${commit.slice(0, 7)} (${place}${changed ? ', with uncommitted changes' : ''})`};
  };
  const files = ['index.html', 'app.webmanifest', 'assets.js', 'share.js', 'direct.js', 'online.js', 'gamepads.js', 'lf2_kate.js'].map(name => from(path.join(dist, name), path.join(dist, '../target/builds.json')));
  files.push(qa ? from(qa, path.join(path.dirname(qa), '../builds.json')) : from(path.join(dist, 'lf2_kate.wasm'), path.join(dist, '../target/builds.json')));
  const places = [...new Set(files.map(file => file.from))];
  const text = places.length === 1 ? places[0]
    : places.map(place => `${files.filter(file => file.from === place).map(file => file.name).join(', ')} from ${place}`).join('; ');
  return {text, files};
}

// Lays pictures out with their captions, to look at many of them at once.
async function contactSheet(browser, server, shots, {columns, width}) {
  const page = await browser.open();
  const escape = text => String(text).replace(/[&<>]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;'})[c]);
  const cells = shots.map(({url, caption, bad, crop}) => `<figure${bad ? ' class=bad' : ''}><img src="${server.url}${url}" style="${
    crop ? `object-view-box:xywh(${crop[0]}px ${crop[1]}px ${crop[2] - crop[0]}px ${crop[3] - crop[1]}px)` : ''}"><figcaption>${escape(caption)}</figcaption></figure>`);
  await page.size(columns * (width + 6) + 6, 600);
  await page.run((html, columns, width) => {
    document.documentElement.innerHTML = `<head><style>body{margin:3px;background:#222;color:#eee;font:12px sans-serif;display:grid;
      grid-template-columns:repeat(${columns},${width}px);gap:6px}figure{margin:0}img{width:100%;display:block}
      .bad{outline:3px solid #f33}figcaption{overflow-wrap:anywhere;padding:2px}</style></head><body>${html}</body>`;
    return Promise.all([...document.images].map(image => image.decode().catch(() => {})));
  }, cells.join(''), columns, width);
  const height = await page.run('document.documentElement.scrollHeight');
  const bytes = await page.screenshot({clip: [0, 0, columns * (width + 6) + 6, height], format: 'jpeg', full: true});
  await page.close();
  return bytes;
}

async function main() {
  const {values, positionals} = parseArgs({allowPositionals: true, options: {
    out: {type: 'string'}, editions: {type: 'string', default: EDITIONS.join()}, dist: {type: 'string', default: 'dist'},
    assets: {type: 'string'}, jobs: {type: 'string', default: '5'}, qa: {type: 'string'}, only: {type: 'string'},
    seed: {type: 'string', default: '1'},
  }});
  const suites = require('./page_scenes.cjs');
  const names = (positionals[0] || '').split(',').filter(Boolean);
  const editions = values.editions.split(',');
  const unknown = [...names.filter(name => !suites[name]), ...editions.filter(name => !EDITIONS.includes(name))];
  if (!names.length || !values.out || unknown.length) {
    throw new Error(`Usage: node tools/page_shots.cjs suite[,suite] --out dir (suites: ${Object.keys(suites).join(', ')})` +
      (unknown.length ? `\nUnknown: ${unknown.join(', ')}` : ''));
  }
  const out = path.resolve(values.out);
  const assets = path.resolve(values.assets || values.dist);
  fs.mkdirSync(out, {recursive: true});
  const build = describeBuild(path.resolve(values.dist), values.qa && path.resolve(values.qa));
  console.log(`built from ${build.text}`);
  const server = await serve([path.resolve(values.dist), assets, out],
    values.qa ? {'/lf2_kate.wasm': path.resolve(values.qa)} : {});
  const browser = await Browser.launch(path.join(out, '.profile'));
  const shots = [];
  const started = new Date().toISOString();
  const loaded = {}; // What the engine had in fact loaded, by suite and edition.
  try {
    const queue = names.flatMap(suite => editions.map(edition => ({suite, edition})));
    const work = async () => {
      for (let job; (job = queue.shift());) {
        const {suite, edition} = job;
        const begun = Date.now();
        const album = new Album(out, suite, edition);
        const page = await browser.open();
        try {
          await page.size(1280, 800);
          await suites[suite]({page, album, edition, browser, server, data: new GameData(assets, edition), qa: !!values.qa,
            only: values.only, url: `${server.url}?ed=${edition}&seed=${values.seed}`});
        } catch (error) {
          album.fail('(stopped)', String(error.stack || error));
        }
        // Music, the sheets of moves and the icon are optional.
        const optional = /^HTTP 404 \/(icons\/.*|favicon\.ico|movesheet\.png|bgm\/.*)$/;
        const problems = [...new Set(page.problems)].filter(text => !optional.test(text));
        if (problems.length) album.fail('(console)', problems.slice(0, 20).join('\n'));
        (loaded[suite] ||= {})[edition] = page.loaded;
        await page.close();
        shots.push(...album.shots);
        const bad = album.shots.filter(shot => shot.findings.length).length;
        console.log(`${suite} ${edition}: ${album.shots.length} pictures, ${bad} with findings, ${((Date.now() - begun) / 1000).toFixed(1)} s`);
      }
    };
    await Promise.all(Array.from({length: Number(values.jobs)}, work));
    for (const suite of names) {
      const report = shots.filter(shot => shot.suite === suite);
      fs.writeFileSync(path.join(out, suite + '.json'), JSON.stringify(report, null, 1));
      fs.writeFileSync(path.join(out, suite + '.run.json'), JSON.stringify({at: started, build, seed: values.seed, loaded: loaded[suite]}, null, 1));
      for (const edition of editions) {
        // Close-ups go on a sheet of their own. Quiet pictures only count when something is wrong with them.
        const pictures = report.filter(shot => shot.file && shot.edition === edition && (!shot.quiet || shot.findings.length));
        const sheets = [[pictures.filter(shot => !shot.crop), '', {columns: 5, width: 380}, 30],
          [pictures.filter(shot => shot.crop), '-close', {columns: 10, width: 185}, 80]];
        for (const [part, suffix, look, size] of sheets) {
          for (let i = 0; i * size < part.length; i++) {
            const cells = part.slice(i * size, i * size + size).map(({file, name, findings, crop}) => ({
              url: `${suite}/${edition}/${file}`, caption: [name, ...findings].join(' · ').slice(0, 200), bad: findings.length > 0, crop,
            }));
            fs.writeFileSync(path.join(out, `${suite}-${edition}${suffix}-${i}.jpg`), await contactSheet(browser, server, cells, look));
          }
        }
      }
    }
  } finally {
    await browser.close();
    server.close();
  }
  for (const {suite, edition, name, findings} of shots) {
    for (const finding of findings) console.log(`! ${suite} ${edition} ${name}: ${finding.split('\n').slice(0, 6).join(' | ')}`);
  }
}

if (require.main === module) main().catch(error => { console.error(error); process.exitCode = 1; });
module.exports = {GameData, EDITIONS, describeBuild};
