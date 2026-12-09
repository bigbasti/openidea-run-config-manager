// Form logic shared by the presentation components: field visibility (`dependsOn`,
// `hideWhenEmpty`), whether the Advanced group opens by default, and which key presses submit.
import type { FormField } from '../shared/formSchema';
import { getPath } from './state';

/** Is `field` rendered for `values`? `dependsOn` must match and `hideWhenEmpty` needs a value. */
export function isFieldVisible(field: FormField, values: Record<string, unknown>): boolean {
  if (field.dependsOn) {
    const dep = getPath(values, field.dependsOn.key);
    const equals = field.dependsOn.equals;
    const matches = Array.isArray(equals) ? equals.includes(dep as string) : dep === equals;
    if (!matches) return false;
  }
  if (field.hideWhenEmpty) {
    const v = getPath(values, field.key);
    if (v === undefined || v === null || v === '') return false;
  }
  return true;
}

/**
 * Does the value hold something the user set? Empty strings, lists and maps and zero are the
 * defaults every adapter starts from. Booleans are not counted: their defaults differ per type and
 * the page cannot know them.
 */
function hasContent(v: unknown): boolean {
  if (v === undefined || v === null) return false;
  if (typeof v === 'string') return v.trim() !== '';
  if (typeof v === 'number') return v !== 0 && !Number.isNaN(v);
  if (Array.isArray(v)) return v.length > 0;
  if (typeof v === 'object') return Object.keys(v as object).length > 0;
  return false;
}

/** The Advanced group opens by default when one of its visible fields holds a value. */
export function advancedHasValues(fields: FormField[], values: Record<string, unknown>): boolean {
  return fields.some(f => f.kind !== 'info' && isFieldVisible(f, values) && hasContent(getPath(values, f.key)));
}

/**
 * Does this Enter key press submit the form? Enter in a single-line field or a select saves, as
 * the IDE's dialogs do; textareas, buttons, checkboxes and popups (`data-enter-local`) keep it.
 */
export function enterSubmits(e: {
  key: string;
  target: EventTarget | null;
  defaultPrevented: boolean;
  shiftKey: boolean;
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  nativeEvent?: { isComposing?: boolean };
}): boolean {
  if (e.key !== 'Enter' || e.defaultPrevented || e.nativeEvent?.isComposing) return false;
  if (e.shiftKey || e.altKey || e.ctrlKey || e.metaKey) return false;
  const t = e.target as HTMLElement | null;
  if (!t || typeof t.closest !== 'function' || t.closest('[data-enter-local]')) return false;
  if (t instanceof HTMLSelectElement) return true;
  if (!(t instanceof HTMLInputElement)) return false;
  return !['checkbox', 'radio', 'button', 'submit', 'reset', 'file'].includes(t.type);
}
