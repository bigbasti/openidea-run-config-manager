// Contract between the Rust adapters' detection context and the forms: every
// `tests/golden/<kind>.context.json` (written by the adapter's `<type>_context_golden` test) must
// build a form whose snapshot is stable and whose `dependsOn` keys name existing fields.
import { describe, expect, test } from 'vitest';
import fs from 'node:fs';
import path from 'node:path';
import type { RunConfigType } from '../shared/types';
import type { FormField, FormSchema } from '../shared/formSchema';
import { schemaFor } from './index';

const GOLDEN_DIR = path.resolve(import.meta.dirname, '../../../tests/golden');
const SUFFIX = '.context.json';

const goldens = fs
  .readdirSync(GOLDEN_DIR)
  .filter((f) => f.endsWith(SUFFIX))
  .sort()
  .map((f) => ({ kind: f.slice(0, -SUFFIX.length) as RunConfigType, file: path.join(GOLDEN_DIR, f) }));

function fieldsOf(schema: FormSchema): FormField[] {
  return Object.values(schema).flat() as FormField[];
}

describe('golden detection contexts', () => {
  test('there is at least one golden context', () => {
    expect(goldens.length).toBeGreaterThan(0);
  });

  describe.each(goldens)('$kind', ({ kind, file }) => {
    const context = JSON.parse(fs.readFileSync(file, 'utf8')) as Record<string, unknown>;

    test('the form built from the context matches the snapshot', () => {
      expect(schemaFor(kind, context)).toMatchSnapshot();
    });

    test('every dependsOn.key names an existing field', () => {
      const fields = fieldsOf(schemaFor(kind, context));
      const keys = new Set(fields.map((f) => f.key));
      for (const f of fields) {
        if (f.dependsOn) expect(keys, `${f.key} dependsOn ${f.dependsOn.key}`).toContain(f.dependsOn.key);
      }
    });
  });
});
