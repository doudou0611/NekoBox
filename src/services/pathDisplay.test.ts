import { describe, expect, it } from 'vitest';
import { formatPath } from './pathDisplay';

describe('filesystem path display', () => {
  it.each([
    [
      String.raw`\\?\UNC\Mac\Home\游戏\HikariFieldGames`,
      '//Mac/Home/游戏/HikariFieldGames',
    ],
    [String.raw`\\?\unc\NAS\Games\ライムライト`, '//NAS/Games/ライムライト'],
    [String.raw`\\NAS\Games\游戏`, '//NAS/Games/游戏'],
    [String.raw`\\?\C:\Games\游戏\game.exe`, 'C:/Games/游戏/game.exe'],
    [String.raw`D:\Games/游戏\Save`, 'D:/Games/游戏/Save'],
    ['C:\\', 'C:/'],
    ['/Users/玩家/游戏', '/Users/玩家/游戏'],
    ['//NAS/Games/游戏', '//NAS/Games/游戏'],
    ['https://example.com/cover.png', 'https://example.com/cover.png'],
    ['', ''],
    [null, ''],
    [undefined, ''],
  ])('displays %s as %s', (path, expected) => {
    expect(formatPath(path)).toBe(expected);
    expect(formatPath(formatPath(path))).toBe(expected);
  });
});
