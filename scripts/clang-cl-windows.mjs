#!/usr/bin/env node
// Inject mapping at compiler invocation: cargo-xwin and native dependency
// builders may replace CFLAGS while configuring Windows SDK include paths.
import { spawnSync } from 'node:child_process';
import { homedir } from 'node:os';
import { resolve } from 'node:path';
const compiler = process.env.NEKOBOX_CLANG_CL;
if (!compiler) {
  console.error('缺少 clang-cl 路径，请通过 Windows 构建脚本运行。');
  process.exit(2);
}
const result = spawnSync(
  compiler,
  [
    `/clang:-ffile-prefix-map=${homedir()}=/build/user`,
    `/clang:-ffile-prefix-map=${resolve(import.meta.dirname, '..')}=/build/nekobox`,
    ...process.argv.slice(2),
  ],
  { stdio: 'inherit' },
);
if (result.error) console.error(result.error.message);
process.exit(result.status ?? 1);
