import { useState, type ReactNode } from 'react';
import type { FormField } from '../../shared/formSchema';
import { getPath, setPath } from '../state';
import { KvEditor } from './KvEditor';
import { KvListEditor, type KvListRow } from './KvListEditor';
import { HttpHeadersEditor } from './HttpHeadersEditor';
import { CodeTextarea } from './CodeTextarea';
import { FolderPathInput } from './FolderPathInput';
import { SelectOrCustom } from './SelectOrCustom';
import { CsvChecklist } from './CsvChecklist';
import { InspectDialog } from './InspectDialog';
import { DependencyList } from './DependencyList';
import { EnvFileList, type EnvFileStatus } from './EnvFileList';
import { Glyph } from '../../tree/icons';
import { IconButton } from '../ui/IconButton';
import { SelectBox } from '../ui/SelectBox';
import { isFieldVisible } from '../fieldLogic';

interface Props {
  field: FormField;
  values: Record<string, unknown>;
  onChange: (next: Record<string, unknown>) => void;
  onPickFolder?: () => void;
  onFocusField?: (key: string | null) => void;
  onFieldAction?: (actionId: string) => void;
  busyActionId?: string | null;
  pending?: Set<string>;
  // Validation results for folderPath fields with `validateBuildPath`.
  // Map key is the field key; value is null when the path is valid,
  // {reason, suggestion?} when not. Undefined means "not validated yet".
  pathWarnings?: Map<string, { reason: string; suggestion?: string } | null>;
  onValidatePath?: (fieldKey: string, buildTool: 'maven' | 'gradle' | 'either', path: string) => void;
  // Server-side field errors from a rejected save or a Fix-invalid open.
  // Lookup by field key. Undefined means "no error"; otherwise the message
  // is rendered below the input and a red border is drawn around the field.
  fieldErrors?: Map<string, string>;
  // Status map for envFileList fields. Keyed by path; value is the
  // per-file load result the extension reported. Empty/undefined while
  // load is in flight — the list shows "loading…" in that state.
  envFileStatus?: Map<string, EnvFileStatus>;
  // Pop the file picker for an envFileList field. App.tsx posts
  // `pickEnvFile` and appends the picked path to the array on reply.
  onAddEnvFile?: () => void;
}

/** The id of a field's control, for its `<label htmlFor>`. */
export function fieldId(key: string): string {
  return `rcm-f-${key.replace(/[^A-Za-z0-9_-]/g, '-')}`;
}

/** The subtle required mark and the "Detecting…" spinner that follow a field's label. */
export function FieldMarks({ field, pending }: { field: FormField; pending?: Set<string> }) {
  return (
    <>
      {field.required && <span className="rcm-req" title="Required" aria-hidden="true">*</span>}
      {pending?.has(field.key) && <span className="rcm-pending" title="Detecting…"><Glyph name="loader" className="rcm-spin" /></span>}
    </>
  );
}

/** The label column of a field row: the label with its marks. */
export function FieldLabel({ field, pending, htmlFor }: { field: FormField; pending?: Set<string>; htmlFor?: string }) {
  return (
    <div className="rcm-label">
      <label htmlFor={htmlFor}>{field.label}</label>
      <FieldMarks field={field} pending={pending} />
    </div>
  );
}

/**
 * The label column of two fields sharing a row (`inlineWith`): both labels, each with its marks,
 * in the order of their controls.
 */
export function PairLabel({ fields, pending }: { fields: [FormField, FormField]; pending?: Set<string> }) {
  return (
    <div className="rcm-label rcm-pair-label">
      {fields.map((f, i) => (
        <span key={f.key} className="rcm-pair-label-part">
          {i > 0 && <span className="rcm-pair-sep" aria-hidden="true">/</span>}
          <label htmlFor={fieldId(f.key)}>{f.label}</label>
          <FieldMarks field={f} pending={pending} />
        </span>
      ))}
    </div>
  );
}

/** Does the field's control label itself (checkbox, banner-only hint), leaving the label column empty? */
function labelsItself(field: FormField): boolean {
  if (field.kind === 'boolean') return true;
  if (field.kind === 'info') return !field.content.rows?.length && !field.content.lists?.length;
  return false;
}

/** Can a `<label htmlFor>` point at the control? Composite editors name themselves instead. */
function hasLabelableControl(field: FormField): boolean {
  return ['text', 'textarea', 'number', 'select', 'folderPath'].includes(field.kind) && !(field.kind === 'textarea' && field.language);
}

/**
 * One row of the form: the label column and the control column (control, inline actions, error,
 * warning and the action row). Hidden fields (`dependsOn`, `hideWhenEmpty`) render nothing.
 */
export function Field(props: Props) {
  const { field, values, pending } = props;
  if (!isFieldVisible(field, values)) return null;
  const own = labelsItself(field);
  return (
    <div className="rcm-field" data-key={field.key}>
      {own ? <div className="rcm-label" /> : (
        <FieldLabel field={field} pending={pending} htmlFor={hasLabelableControl(field) ? fieldId(field.key) : undefined} />
      )}
      <FieldControl {...props} />
    </div>
  );
}

/** The control column of a field: control, inline actions, error, warning and the action row. */
export function FieldControl({ field, values, pending, onChange, onPickFolder, onFocusField, onFieldAction, busyActionId, pathWarnings, onValidatePath, fieldErrors, envFileStatus, onAddEnvFile }: Props) {
  const [inspectOpen, setInspectOpen] = useState(false);
  if (!isFieldVisible(field, values)) return null;

  const v = getPath(values, field.key);
  const set = (next: unknown) => onChange(setPath(values, field.key, next));
  const focus = () => onFocusField?.(field.key);
  // Blur intentionally does NOT clear the focused key. If blur reset the
  // help panel to empty, its height would collapse just as the user moves
  // toward the Save button — shifting the button out from under the cursor
  // and causing a second click. The help text for the last-focused field
  // stays visible until another field GAINS focus.
  const blur = () => { /* keep previous help until next focus */ };

  const action = field.action;
  const actionBusy = action ? busyActionId === action.id : false;
  const inspectable = field.inspectable && typeof v === 'string';
  const errorMessage = fieldErrors?.get(field.key);

  const inspect = inspectable ? (
    <IconButton
      icon="eye"
      label="Inspect tokens"
      tooltip="Split view — see each token on its own line"
      onClick={() => setInspectOpen(true)}
    />
  ) : null;

  return (
    <div className="rcm-control">
      <div className="rcm-control-row" data-invalid={errorMessage ? '' : undefined}>
        <div className="rcm-control-main">
          {renderInput(field, v, set, {
            id: fieldId(field.key),
            ariaLabel: hasLabelableControl(field) ? undefined : field.label,
            ariaRequired: field.required ? true : undefined,
            onPickFolder,
            focus,
            blur,
            pathWarning: pathWarnings?.get(field.key),
            onValidatePath,
            envFileStatus,
            onAddEnvFile,
            trailing: field.kind === 'text' ? inspect : null,
            marks: <FieldMarks field={field} pending={pending} />,
          })}
        </div>
        {field.kind !== 'text' && inspect}
        {action?.inline && (
          <button
            type="button"
            className="secondary rcm-small"
            title={action.title ?? action.label}
            aria-label={action.title ?? action.label}
            aria-busy={actionBusy || undefined}
            disabled={actionBusy}
            onClick={() => onFieldAction?.(action.id)}
          >
            {actionBusy ? (action.busyLabel ?? 'Working…') : action.label}
          </button>
        )}
      </div>
      {errorMessage && (
        <div className="rcm-message" data-tone="danger" role="alert">
          <Glyph name="error" />
          <span>{errorMessage}</span>
        </div>
      )}
      {/* Non-blocking advisory warning. Differs from errorMessage (red,
          save-blocking) — this is informational only.
          Adapter-driven: e.g. "DevTools not on the classpath" under
          Rebuild on save. Suppressed when an error is already shown on
          the same field to avoid piling on.
          Also respects `warningDependsOn` — the adapter can defer the
          warning until the feature it's advising about is actually on
          (e.g. don't mention DevTools until the user ticks the box). */}
      {!errorMessage && field.warning && warningDependencyMatches(field, values) && (
        <div className="rcm-message" data-tone="warning">
          <Glyph name="warning" />
          <span>{field.warning}</span>
        </div>
      )}
      {action && !action.inline && (
        <div className="rcm-action-row">
          <button
            type="button"
            className="secondary rcm-small"
            disabled={actionBusy}
            aria-busy={actionBusy || undefined}
            onClick={() => onFieldAction?.(action.id)}
            title={action.title ?? (actionBusy ? 'See Output → Run Configurations for progress' : undefined)}
          >
            {actionBusy && <Glyph name="loader" className="rcm-spin" />}
            {actionBusy ? (action.busyLabel ?? 'Working…') : action.label}
          </button>
          {action.sideToggle && (
            <label
              className="rcm-check"
              onFocus={() => onFocusField?.(action.sideToggle!.key)}
              onBlur={() => onFocusField?.(null)}
            >
              <input
                type="checkbox"
                checked={Boolean(getPath(values, action.sideToggle.key))}
                onChange={e => onChange(setPath(values, action.sideToggle!.key, e.target.checked))}
              />
              <span>{action.sideToggle.label}</span>
            </label>
          )}
        </div>
      )}
      {inspectOpen && inspectable && (
        <InspectDialog
          title={field.label}
          value={String(v ?? '')}
          onClose={() => setInspectOpen(false)}
        />
      )}
    </div>
  );
}

// `field.warning` alone would always render. `warningDependsOn` gates it:
// only show the warning when the value at another field matches. Lets the
// Spring Boot adapter defer the DevTools-missing hint until the user
// actually enables Rebuild on save — a silent default-off checkbox has no
// business flashing a yellow banner at load time.
//
// Two shapes supported — single key/equals, or an `all:` list that
// requires every condition to match (AND). Used for cross-field warnings
// like Tomcat's reloadable+war trap.
function warningDependencyMatches(field: FormField, values: Record<string, unknown>): boolean {
  const wd = field.warningDependsOn;
  if (!wd) return true;
  if ('all' in wd) return wd.all.every(c => singleConditionMatches(c, values));
  return singleConditionMatches(wd, values);
}

function singleConditionMatches(
  cond: { key: string; equals: string | string[] | boolean },
  values: Record<string, unknown>,
): boolean {
  const dep = getPath(values, cond.key);
  const equals = cond.equals;
  if (Array.isArray(equals)) return equals.includes(dep as string);
  return dep === equals;
}

interface RenderHandlers {
  id: string;
  /** The accessible name when no `<label htmlFor>` names the control. */
  ariaLabel?: string;
  /** `aria-required` of the control: the visible `*` mark is hidden from assistive technology. */
  ariaRequired?: true;
  onPickFolder?: () => void;
  focus: () => void;
  blur: () => void;
  pathWarning?: { reason: string; suggestion?: string } | null;
  onValidatePath?: (fieldKey: string, buildTool: 'maven' | 'gradle' | 'either', path: string) => void;
  // Used by the new envFileList kind. Pulled into RenderHandlers because
  // every field-level callback already lives here, keeping renderInput's
  // signature stable.
  envFileStatus?: Map<string, EnvFileStatus>;
  onAddEnvFile?: () => void;
  /** Icon buttons drawn inside a text field's frame (e.g. Inspect). */
  trailing?: ReactNode;
  /** The required mark and spinner, for a control that carries its own label (checkbox). */
  marks?: ReactNode;
}

function renderInput(field: FormField, v: any, set: (x: any) => void, h: RenderHandlers) {
  switch (field.kind) {
    case 'text': {
      const input = (
        <input
          id={h.id}
          aria-label={h.ariaLabel}
          aria-required={h.ariaRequired}
          value={v ?? ''}
          placeholder={field.placeholder ?? ''}
          onChange={e => set(e.target.value)}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
      return h.trailing ? <div className="rcm-input-group">{input}{h.trailing}</div> : input;
    }
    case 'textarea':
      // When the schema asks for a language, render via the highlighted
      // overlay component so JSON / assert-script editors show colors.
      if (field.language) {
        return (
          <CodeTextarea
            value={v ?? ''}
            placeholder={field.placeholder ?? ''}
            rows={field.rows ?? 3}
            language={field.language}
            ariaLabel={h.ariaLabel ?? field.label}
            ariaRequired={h.ariaRequired}
            onChange={set}
            onFocus={h.focus}
            onBlur={h.blur}
          />
        );
      }
      return (
        <textarea
          id={h.id}
          aria-label={h.ariaLabel}
          aria-required={h.ariaRequired}
          value={v ?? ''}
          placeholder={field.placeholder ?? ''}
          rows={field.rows ?? 3}
          readOnly={field.readOnly}
          onChange={e => set(e.target.value)}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    case 'number':
      return (
        <input
          id={h.id}
          aria-label={h.ariaLabel}
          aria-required={h.ariaRequired}
          type="number"
          className="rcm-number"
          value={v ?? ''}
          onChange={e => set(e.target.value === '' ? undefined : Number(e.target.value))}
          min={field.min}
          max={field.max}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    case 'select':
      return (
        <SelectBox>
          <select
            id={h.id}
            aria-label={h.ariaLabel}
            aria-required={h.ariaRequired}
            value={v ?? ''}
            onChange={e => set(e.target.value)}
            onFocus={h.focus}
            onBlur={h.blur}
          >
            {field.options.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
          </select>
        </SelectBox>
      );
    case 'selectOrCustom':
      return (
        <SelectOrCustom
          value={(v as string) ?? ''}
          options={field.options}
          placeholder={field.placeholder}
          ariaLabel={h.ariaLabel ?? field.label}
          ariaRequired={h.ariaRequired}
          onChange={set}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    case 'csvChecklist':
      return (
        <CsvChecklist
          value={(v as string) ?? ''}
          options={field.options}
          placeholder={field.placeholder}
          onChange={set}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    case 'boolean':
      // The checkbox carries the field's label, as the IDE's checkboxes do (the label column
      // stays empty).
      return (
        <label className="rcm-check">
          <input
            type="checkbox"
            aria-required={h.ariaRequired}
            checked={Boolean(v)}
            onChange={e => set(e.target.checked)}
            onFocus={h.focus}
            onBlur={h.blur}
          />
          <span>{field.label}</span>
          {h.marks}
        </label>
      );
    case 'kv':
      return (
        <KvEditor
          label={field.label}
          value={(v as Record<string, string>) ?? {}}
          onChange={set}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    case 'kvList':
      return (
        <KvListEditor
          label={field.label}
          value={(v as KvListRow[]) ?? []}
          onChange={set}
          onFocus={h.focus}
          onBlur={h.blur}
          placeholder={field.placeholder}
        />
      );
    case 'httpHeaders':
      return (
        <HttpHeadersEditor
          label={field.label}
          value={(v as KvListRow[]) ?? []}
          onChange={set}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    case 'folderPath': {
      const validate = field.validateBuildPath;
      return (
        <FolderPathInput
          id={h.id}
          ariaLabel={h.ariaLabel}
          ariaRequired={h.ariaRequired}
          value={v ?? ''}
          onChange={set}
          onPick={() => h.onPickFolder?.()}
          onFocus={h.focus}
          onBlur={() => {
            h.blur();
            if (validate && h.onValidatePath) {
              h.onValidatePath(field.key, validate, (v as string) ?? '');
            }
          }}
          warning={h.pathWarning}
          onApplySuggestion={(path) => set(path)}
        />
      );
    }
    case 'info':
      return <InfoPanel content={field.content} />;
    case 'dependencyList':
      return (
        <DependencyList
          value={(v as Array<{ ref: string; delaySeconds?: number }> | undefined) ?? []}
          options={field.options}
          onChange={set}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    case 'envFileList': {
      const list = (v as string[] | undefined) ?? [];
      return (
        <EnvFileList
          label={field.label}
          files={list}
          status={h.envFileStatus ?? new Map()}
          onAdd={() => h.onAddEnvFile?.()}
          onRemove={idx => set(list.filter((_, i) => i !== idx))}
          onFocus={h.focus}
          onBlur={h.blur}
        />
      );
    }
  }
}

const BANNER_ICON = { muted: 'info', running: 'play', stopped: 'circle-slash', warning: 'warning' } as const;

// Detection results and the Docker container summary: a banner becomes a subtle inline hint
// (icon + muted text); key/value rows and lists render flat, without a box.
function InfoPanel({ content }: { content: import('../../shared/formSchema').InfoContent }) {
  return (
    <div className="rcm-info">
      {content.banner && (
        <div className="rcm-hint" data-tone={content.banner.kind}>
          <Glyph name={BANNER_ICON[content.banner.kind]} />
          <span>{content.banner.text}</span>
        </div>
      )}
      {content.rows && content.rows.length > 0 && (
        <div className="rcm-info-rows">
          {content.rows.map((r, i) => [
            <div key={`k${i}`} className="rcm-info-key">{r.label}</div>,
            <div key={`v${i}`} className="rcm-info-value">{r.value}</div>,
          ])}
        </div>
      )}
      {content.lists?.map((l, i) => (
        <div key={`l${i}`} className="rcm-info-list">
          <div className="rcm-info-key">{l.label}</div>
          <ul>
            {l.items.map((item, j) => (
              <li key={j}>{item}</li>
            ))}
          </ul>
        </div>
      ))}
    </div>
  );
}
