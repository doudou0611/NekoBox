import { describe, expect, it } from 'vitest';
import { sidebarWidthBounds } from './sidebarLayout';

describe('侧栏拖动边界', () => {
  it('给最小 Windows 窗口的正文保留 480px，宽窗口不超过 460px', () => {
    expect(sidebarWidthBounds(800)).toEqual({ min: 240, max: 320 });
    expect(sidebarWidthBounds(1280)).toEqual({ min: 240, max: 460 });
  });
});
