import type { PreviewGame } from '../preview/data';
import type { GameDetail } from '../types/domain';
import { catalogPlainText } from './catalogDetails';

export interface GamePassage {
  game_id: string;
  title: string;
  text: string;
  kind: 'quotation' | 'excerpt' | 'empty';
}

/** Existing introductions are the source, never an invented or unattributed dialogue. */
export function gamePassage(
  game?: PreviewGame,
  detail?: Pick<GameDetail, 'id' | 'description'>,
): GamePassage | null {
  if (!game) return null;
  const result = { game_id: game.game_id, title: game.title };
  const raw =
    detail?.id === game.game_id ? detail.description || '' : game.description;
  // A marked spoiler section and everything after it cannot become a welcome line.
  const safe = raw.split(/\[spoiler(?:[=\]])|<spoiler\b/i)[0] || '';
  const plain = catalogPlainText(
    safe
      .replace(/<(script|style)\b[^>]*>[\s\S]*?<\/\1>/gi, '')
      .replace(/\[(?:quote)(?:=[^\]]*)?\]([\s\S]*?)\[\/quote\]/gi, '\n“$1”\n')
      .replace(/<blockquote\b[^>]*>([\s\S]*?)<\/blockquote>/gi, '\n“$1”\n')
      .replace(/<\/?(?:p|div|h[1-6])\b[^>]*>/gi, '\n'),
  )
    .replace(/&nbsp;|&#160;/gi, ' ')
    .replace(/&amp;/gi, '&')
    .replace(/&quot;/gi, '"');
  const lines = plain
    .split(/[\r\n]+/)
    .map((line) => line.replace(/\s+/g, ' ').trim())
    .filter(Boolean);
  const usable = (line: string) =>
    line.length >= 10 &&
    !/https?:\/\/|copyright|©|尚未填写作品简介|当前资料来自本地目录|暂无(?:作品)?简介|简介待补充/i.test(
      line,
    ) &&
    line !== game.title &&
    line !== game.subtitle;
  for (const line of lines) {
    const match =
      /^(?:「([^「」]+)」|『([^『』]+)』|“([^“”]+)”|"([^"\n]+)")[。.!！?？]?$/.exec(
        line,
      );
    const quote = match
      ?.slice(1)
      .find(Boolean)
      ?.trim()
      .replace(/^[「『“"]+|[」』”"]+$/g, '');
    if (quote && usable(quote))
      return { ...result, text: quote, kind: 'quotation' };
  }
  const paragraph = lines.find(usable);
  if (!paragraph) return { ...result, text: '作品简介待补充', kind: 'empty' };
  const sentence =
    paragraph.match(/^.+?[。！？!?](?:[」』”"])?/u)?.[0] || paragraph;
  return {
    ...result,
    text: sentence,
    kind: 'excerpt',
  };
}
