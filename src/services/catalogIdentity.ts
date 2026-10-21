import type { SourcedField } from '../types/domain';

/** Platform names participate in identity; display aliases and user edits do not. */
export function catalogBindingKey(
  fields: SourcedField[],
  providers = ['kun', 'vndb', 'bangumi', 'steam', 'hikarifield'],
): string {
  return JSON.stringify(
    [
      ...new Set(
        fields
          .filter(
            (f) =>
              !f.manually_edited &&
              providers.includes(f.provider) &&
              f.remote_id,
          )
          .map((f) =>
            ['steam', 'hikarifield'].includes(f.provider) &&
            ['title', 'title_zh', 'title_ja', 'title_en'].includes(f.field)
              ? `${f.provider}:${f.remote_id}:${f.field}:${f.value}`
              : `${f.provider}:${f.remote_id}`,
          ),
      ),
    ].sort(),
  );
}
