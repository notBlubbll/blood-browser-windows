// Run from the repository root after preparing the engine and building frame_probe.
import {execFileSync} from 'node:child_process';
import {mkdirSync, writeFileSync} from 'node:fs';
import {resolve} from 'node:path';
import {decode} from '../../work/source/tests/lab/png.mjs';

const engine = resolve(process.argv[2] ?? 'out/Blood Desktop/blood-browser-windows-x64.exe');
const cwd = resolve('out/blood-ui');
mkdirSync(cwd, {recursive: true});
for (const [name, left, right] of [['first', 'red', 'blue'], ['second', 'lime', 'red']]) {
  const html = `<body style="margin:0;background:${right}"><div style="width:50%;height:400px;background:${left}">${name}</div>`;
  const capture = execFileSync(engine, ['screenshot', '--viewport', '640x400', '--html', html, '--json']);
  const {w, h, data} = decode(Buffer.from(JSON.parse(capture).base64, 'base64'));
  const sample = x => [...data.subarray((200*w+x)*4, (200*w+x)*4+4)].join(',');
  const expected = {red:'255,0,0,255', blue:'0,0,255,255', lime:'0,255,0,255'};
  if (w !== 640 || h !== 400 || sample(80) !== expected[left] || sample(560) !== expected[right]) {
    throw new Error(`Unexpected ${name} engine pixels: ${w}x${h} ${sample(80)} ${sample(560)}`);
  }
  writeFileSync(resolve(cwd, `${name}.rgba`), data);
}
execFileSync(resolve('tests/blood-ui/frame_probe.exe'), [], {cwd, stdio: 'inherit'});
console.log('PASS: two Blood Browser images presented through one Blood UI external texture slot');
