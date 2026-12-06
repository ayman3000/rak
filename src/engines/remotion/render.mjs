// rak's Remotion engine. It is kept in one place and used by every project:
// the video's code and the finished files stay in the project's folder; the
// packages, Chrome and anything Remotion keeps stay here.
//
//   node render.mjs browser                       Chrome, once
//   node render.mjs list   ENTRY                  the compositions
//   node render.mjs still  ENTRY --id ID [--frame N] [--out FILE.png]
//   node render.mjs render ENTRY --id ID [--out FILE.mp4] [--codec h264|vp8|prores|gif]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const modules = path.join(here, 'node_modules');
const [cmd, entryArg, ...rest] = process.argv.slice(2);
const flag = (name, d) => { const i = rest.indexOf('--' + name); return i >= 0 && rest[i + 1] !== undefined ? rest[i + 1] : d; };
const fail = (why) => { console.error(why); process.exit(2); };

if (!['browser', 'list', 'still', 'render'].includes(cmd)) {
  fail('usage: node render.mjs list|still|render ENTRY --id ID [--out FILE] [--frame N] [--codec C]');
}
// Paths are read from where the command was run, before moving here.
const entry = entryArg ? path.resolve(entryArg) : null;
const id = flag('id');
const out = path.resolve(flag('out', cmd === 'still' ? `out/${id}.png` : `out/${id}.mp4`));
// Files used with staticFile(): the "public" folder next to the code's folder.
const publicDir = entry ? path.join(path.dirname(path.dirname(entry)), 'public') : null;
process.chdir(here);

const { bundle } = await import('@remotion/bundler');
const { renderMedia, renderStill, selectComposition, getCompositions, ensureBrowser } = await import('@remotion/renderer');

await ensureBrowser({
  // Asked every time for the version; only a real download reports progress.
  onBrowserDownload: () => {
    let last = -1;
    return {
      version: null,
      onProgress: ({ percent }) => {
        if (last < 0) console.error('Downloading Chrome for Remotion (once)…');
        const p = Math.floor(percent * 4);
        if (p !== last) { last = p; console.error(`  ${p * 25}%`); }
      },
    };
  },
});
if (cmd === 'browser') process.exit(0);
if (!entry || !fs.existsSync(entry)) fail(`No such file: ${entryArg ?? '(none given)'}`);
if (cmd !== 'list' && !id) fail('--id is needed: the composition to render (see: list).');

const serveUrl = await bundle({
  entryPoint: entry,
  enableCaching: false,
  publicDir: publicDir && fs.existsSync(publicDir) ? publicDir : undefined,
  webpackOverride: (c) => ({
    ...c,
    resolve: { ...c.resolve, modules: [modules, 'node_modules'] },
    resolveLoader: { ...(c.resolveLoader || {}), modules: [modules, 'node_modules'] },
  }),
});

if (cmd === 'list') {
  for (const c of await getCompositions(serveUrl)) {
    console.log(`${c.id}  ${c.width}x${c.height}  ${c.durationInFrames} frames at ${c.fps} fps (${(c.durationInFrames / c.fps).toFixed(1)} s)`);
  }
  process.exit(0);
}
const composition = await selectComposition({ serveUrl, id });
fs.mkdirSync(path.dirname(out), { recursive: true });
if (cmd === 'still') {
  const frame = Math.min(Number(flag('frame', Math.floor(composition.durationInFrames / 2))), composition.durationInFrames - 1);
  await renderStill({ composition, serveUrl, output: out, frame });
} else {
  let last = -1;
  await renderMedia({
    composition, serveUrl, outputLocation: out, codec: flag('codec', 'h264'),
    onProgress: ({ progress }) => { const p = Math.floor(progress * 4); if (p !== last) { last = p; console.error(`rendering ${p * 25}%`); } },
  });
}
console.log(out);
