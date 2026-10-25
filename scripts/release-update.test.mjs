import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  createUpdateManifest,
  validateReleaseManifest,
  writeReleaseChecksums,
  readRepositoryVersion,
} from './release-update.mjs';

test('release manifests require every repository version file to agree', () => {
  const root = mkdtempSync(join(tmpdir(), 'nekobox-version-'));
  const version = (value) => `{"version":"${value}"}\n`;
  const writeVersions = (npm = '0.1.1', cargo = '0.1.1', lock = cargo) => {
    mkdirSync(join(root, 'src-tauri'), { recursive: true });
    writeFileSync(join(root, 'src-tauri/tauri.conf.json'), version('0.1.1'));
    writeFileSync(join(root, 'package.json'), version(npm));
    writeFileSync(
      join(root, 'src-tauri/Cargo.toml'),
      `[package]\nname="galgame-manager"\nversion="${cargo}"\n`,
    );
    writeFileSync(
      join(root, 'src-tauri/Cargo.lock'),
      `[[package]]\nname = "galgame-manager"\nversion = "${lock}"\n`,
    );
  };
  try {
    writeVersions();
    assert.equal(readRepositoryVersion(root), '0.1.1');
    for (const [npm, cargo, lock] of [
      ['0.1.2', '0.1.1', '0.1.1'],
      ['0.1.1', '0.1.2', '0.1.2'],
      ['0.1.1', '0.1.1', '0.1.2'],
    ]) {
      writeVersions(npm, cargo, lock);
      assert.throws(() => readRepositoryVersion(root), /版本号不一致/);
    }
  } finally {
    rmSync(root, { recursive: true });
  }
});

test('complete manifests pin both architectures to the same release and embed signature contents', () => {
  const manifest = createUpdateManifest({
    version: '0.1.10',
    signatures: { x64: 'x64-signature\n', arm64: 'arm-signature\n' },
    publishedAt: '2026-10-04T00:00:00Z',
  });
  assert.equal(manifest.platforms['windows-x86_64'].signature, 'x64-signature');
  assert.equal(
    manifest.platforms['windows-aarch64'].url,
    'https://github.com/doudou0611/NekoBox/releases/download/0.1.10/NekoBox_0.1.10_arm64-setup.exe',
  );
  assert.match(manifest.portable['windows-x86_64'].url, /x64-portable.zip$/);
});
test('published manifests must use the actual tag even when all version numbers match', () => {
  const version = '0.1.3';
  const repository = 'https://github.com/doudou0611/NekoBox';
  const files = ['latest.json', 'SHA256SUMS.txt'];
  for (const arch of ['x64', 'arm64'])
    for (const suffix of ['-setup.exe', '-setup.exe.sig', '-portable.zip'])
      files.push(`NekoBox_${version}_${arch}${suffix}`);
  const release = {
    tag_name: version,
    html_url: `${repository}/releases/tag/${version}`,
    draft: false,
    prerelease: false,
    assets: files.map((name) => ({
      name,
      browser_download_url: `${repository}/releases/download/${version}/${name}`,
    })),
  };
  const create = (tag) =>
    createUpdateManifest({
      version,
      tag,
      signatures: { x64: 'x', arm64: 'a' },
    });
  assert.doesNotThrow(() => validateReleaseManifest(release, create(version)));
  for (const tag of ['V0.1.3', 'v0.1.3'])
    assert.throws(
      () => validateReleaseManifest(release, create(tag)),
      /实际 Release 标签/,
    );
  const badPortable = create(version);
  badPortable.portable['windows-aarch64'].url = badPortable.portable[
    'windows-aarch64'
  ].url.replace('/0.1.3/', '/V0.1.3/');
  assert.throws(() => validateReleaseManifest(release, badPortable));
  assert.throws(() =>
    validateReleaseManifest({ ...release, prerelease: true }, create(version)),
  );
  assert.throws(
    () =>
      validateReleaseManifest(
        { ...release, assets: release.assets.slice(1) },
        create(version),
      ),
    /latest.json/,
  );
});
test('uppercase release tags keep download URLs case exact and reject mismatched versions', () => {
  const signatures = { x64: 'x', arm64: 'a' };
  const manifest = createUpdateManifest({
    version: '0.1.2',
    tag: 'V0.1.2',
    signatures,
  });
  assert.match(
    manifest.platforms['windows-x86_64'].url,
    /\/download\/V0\.1\.2\//,
  );
  assert.match(
    manifest.portable['windows-aarch64'].url,
    /\/download\/V0\.1\.2\//,
  );
  for (const tag of ['V0.1.1', 'v0.1', 'latest', '../V0.1.2'])
    assert.throws(() =>
      createUpdateManifest({ version: '0.1.2', tag, signatures }),
    );
});
test('unprefixed release tags match GitHub assets without introducing a v prefix', () => {
  const manifest = createUpdateManifest({
    version: '0.1.2',
    tag: '0.1.2',
    signatures: { x64: 'x', arm64: 'a' },
  });
  for (const assets of [manifest.platforms, manifest.portable])
    for (const asset of Object.values(assets))
      assert.match(asset.url, /\/download\/0\.1\.2\//);
  for (const tag of ['0.1.1', '0.1.2/evil', '0.1.2?query', '0.1.2#fragment'])
    assert.throws(() =>
      createUpdateManifest({
        version: '0.1.2',
        tag,
        signatures: { x64: 'x', arm64: 'a' },
      }),
    );
});
test('partial signatures and malformed versions cannot be published as automatic updates', () => {
  const signatures = { x64: 'x', arm64: 'a' };
  assert.throws(() =>
    createUpdateManifest({ version: '0.1.1', signatures: { x64: 'x' } }),
  );
  for (const version of ['V0.1', '0.1', '01.1.0', '0.1.1-beta.1', '../0.1.1'])
    assert.throws(() => createUpdateManifest({ version, signatures }));
  assert.throws(() =>
    createUpdateManifest({
      version: '0.1.1',
      signatures,
      publishedAt: 'invalid',
    }),
  );
});
test('checksums cover manifest/signatures and never include signing keys or staging files', () => {
  const directory = mkdtempSync(join(tmpdir(), 'nekobox-release-'));
  try {
    for (const file of [
      'NekoBox_0.1.1_x64-setup.exe',
      'NekoBox_0.1.1_x64-setup.exe.sig',
      'NekoBox_0.1.1_x64-portable.zip',
      'latest.json',
      'updater.key',
      'notes.md',
    ])
      writeFileSync(join(directory, file), 'fixture');
    writeReleaseChecksums(directory);
    const sums = readFileSync(join(directory, 'SHA256SUMS.txt'), 'utf8');
    assert.equal(sums.trim().split('\n').length, 4);
    assert.match(sums, /latest.json/);
    assert.doesNotMatch(sums, /updater.key|notes.md/);
  } finally {
    rmSync(directory, { recursive: true });
  }
});
