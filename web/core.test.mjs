import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { start } from './page/core.js';

const [fixture, ...modules] = process.env.POMBO_WEB.split(':');
const cases = JSON.parse(readFileSync(fixture));
const bytes = (t) => new Uint8Array(Buffer.from(t, 'base64url'));
const refused = (why) => (e) => e.why === why;

assert.equal(modules.length, 2, 'the module with SIMD and the one without');
for (const module of modules) {
  test(`${module.split('/').at(-1)} opens what the native code sealed, byte for byte`, async () => {
    const core = await start(readFileSync(module));
    assert.ok(cases.length >= 8);
    for (const c of cases) {
      const link = core.openLink(c.link);
      assert.deepEqual([link.hasPin, link.addresses, link.name], [c.pin !== '', ['192.0.2.7:53912'], 'relay.example.org']);
      assert.deepEqual(core.claim(c.pin), bytes(c.claim));
      const manifest = core.manifest(bytes(c.manifest));
      const plain = bytes(c.plain);
      assert.deepEqual([manifest.name, manifest.size, manifest.chunks], ['naïve photo.jpg', plain.length, c.chunks.length]);
      const got = c.chunks.map((sealed, i) => core.chunk(i, bytes(sealed)));
      assert.ok(Buffer.concat(got).equals(Buffer.from(plain)));
    }
  });

  test(`${module.split('/').at(-1)} refuses what was touched, and the wrong PIN`, async () => {
    const core = await start(readFileSync(module));
    const c = cases.at(-1);
    assert.throws(() => core.openLink(c.link.slice(0, -1)), refused('incomplete'));
    core.openLink(c.link);
    assert.throws(() => core.claim(''), refused('not-a-pin'));
    core.claim('042138');
    assert.throws(() => core.manifest(bytes(c.manifest)), refused('damaged'));
    core.claim(c.pin);
    core.manifest(bytes(c.manifest));
    const touched = bytes(c.chunks[1]);
    touched[100] ^= 1;
    assert.throws(() => core.chunk(1, touched), refused('damaged'));
    assert.throws(() => core.chunk(0, bytes(c.chunks[1])), refused('damaged'));
    core.chunk(1, bytes(c.chunks[1]));
  });
}
