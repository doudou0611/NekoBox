import { catalogName } from './catalogStory';
type Row = Record<string, unknown>;
const row = (v: unknown): Row =>
  v != null && typeof v === 'object' && !Array.isArray(v) ? (v as Row) : {};
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const text = (v: unknown) => (typeof v === 'string' ? v.trim() : '');
export function catalogPlainText(value: unknown) {
  return text(value)
    .replace(/<br\s*\/?\s*>/gi, '\n')
    .replace(
      /\[(?:url|quote)(?:=[^\]]*)?\]([\s\S]*?)\[\/(?:url|quote)\]/gi,
      '$1',
    )
    .replace(/\[\/?(?:b|i|u|s|spoiler)\]/gi, '')
    .replace(/<[^>]*>/g, '')
    .replace(/\[([^\]]+)\]\(https?:\/\/[^)]+\)/g, '$1');
}
export function characterSheet(value: Record<string, unknown>) {
  const introductions = list(value.intros)
    .map(row)
    .filter((v) => text(v.value))
    .sort((a, b) => {
      const priority = (v: Row) =>
        text(v.lang).startsWith('zh') ? 0 : text(v.lang) === 'ja' ? 1 : 2;
      return (
        priority(a) - priority(b) ||
        Number(a.is_machine === true) - Number(b.is_machine === true)
      );
    });
  const facts: { label: string; value: string }[] = [];
  const gender = (
    { male: '男性', female: '女性', other: '其他' } as Record<string, string>
  )[text(value.gender)];
  if (gender) facts.push({ label: '性别', value: gender });
  if (text(value.birthday))
    facts.push({
      label: '生日',
      value: text(value.birthday).replace('-', ' 月 ') + ' 日',
    });
  for (const [key, label, unit] of [
    ['height_cm', '身高', 'cm'],
    ['weight_kg', '体重', 'kg'],
  ] as const)
    if (
      typeof value[key] === 'number' &&
      Number.isFinite(value[key]) &&
      value[key] > 0
    )
      facts.push({ label, value: `${value[key]} ${unit}` });
  if (text(value.blood_type))
    facts.push({ label: '血型', value: text(value.blood_type).toUpperCase() });
  const m = row(value.measurements);
  const measurements = [
    ['bust_cm', 'B'],
    ['waist_cm', 'W'],
    ['hip_cm', 'H'],
  ].flatMap(([key, label]) =>
    typeof m[key!] === 'number' && Number(m[key!]) > 0
      ? [`${label} ${m[key!]}`]
      : [],
  );
  if (text(m.cup)) facts.push({ label: '罩杯', value: text(m.cup) });
  if (measurements.length)
    facts.push({ label: '三围', value: measurements.join(' / ') });
  return {
    name: catalogName(value),
    facts,
    introduction: catalogPlainText(introductions[0]?.value),
    aliases: [
      ...new Set(
        [
          value.latin,
          ...Object.values(row(value.localized)).map((name) => row(name).value),
          ...list(value.aliases),
        ]
          .map(
            (a) =>
              text(a) ||
              text(row(a).value) ||
              text(row(a).name) ||
              catalogName(a),
          )
          .filter(Boolean),
      ),
    ],
    traits: [
      ...new Set(
        list(value.traits)
          .map((a) => catalogName(row(a).trait) || catalogName(a))
          .filter(Boolean),
      ),
    ],
  };
}
export const aspectNames = [
  ['art', '画面'],
  ['story', '剧情'],
  ['music', '音乐'],
  ['character', '角色'],
  ['route', '分支'],
  ['system', '系统'],
  ['voice', '配音'],
  ['replay_value', '重玩'],
] as const;
export interface PublicReview {
  id: string;
  userId: string;
  score: number;
  summary: string;
  spoiler: boolean;
  recommend: string;
  completion: string;
  date: string;
  aspects: { key: string; label: string; score: number | null }[];
}
export function publicReviews(values: unknown[], work: string): PublicReview[] {
  return values.flatMap((value) => {
    const r = row(value);
    const id = text(r.id),
      userId = text(r.user_id);
    const score = r.overall;
    if (
      r.object !== 'rating' ||
      text(r.work_id) !== work ||
      !/^\d{1,20}$/.test(id) ||
      !/^\d{1,20}$/.test(userId) ||
      typeof score !== 'number' ||
      !Number.isInteger(score) ||
      score < 1 ||
      score > 10
    )
      return [];
    const state = row(r.work_state);
    const aspects = row(r.aspect_scores);
    return [
      {
        id,
        userId,
        score,
        summary: text(r.short_summary),
        spoiler: r.spoiler_level !== 'none',
        recommend:
          (
            {
              strong_no: '强烈不推荐',
              no: '不推荐',
              neutral: '中立',
              yes: '推荐',
              strong_yes: '强烈推荐',
            } as Record<string, string>
          )[text(r.recommend)] || '未提供推荐程度',
        completion:
          (
            {
              all: '全线通关',
              main: '主线通关',
              one_route: '单线通关',
            } as Record<string, string>
          )[text(state.completion)] ||
          (
            {
              wish: '想玩',
              doing: '在玩',
              done: '已通关',
              on_hold: '搁置',
              dropped: '弃坑',
            } as Record<string, string>
          )[text(state.state)] ||
          '',
        date: text(r.updated_at) || text(r.created_at),
        aspects: aspectNames.map(([key, label]) => ({
          key,
          label,
          score:
            typeof aspects[key] === 'number' &&
            Number.isFinite(aspects[key]) &&
            Number(aspects[key]) >= 1 &&
            Number(aspects[key]) <= 10
              ? Number(aspects[key])
              : null,
        })),
      },
    ];
  });
}
