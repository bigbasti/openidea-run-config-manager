import { useMemo, type ReactElement } from 'react';
import type { FormSchema, FormField } from '../shared/formSchema';
import type { RunConfig } from '../shared/types';
import { buildCommandPreview } from '../shared/buildCommandPreview';
import { Field, FieldControl, PairLabel } from './form/Field';
import type { EnvFileStatus } from './form/EnvFileList';
import { Collapsible } from './ui/Collapsible';
import { advancedHasValues, isFieldVisible } from './fieldLogic';

interface Props {
  schema: FormSchema;
  values: Partial<RunConfig>;
  onChange: (next: Partial<RunConfig>) => void;
  onPickFolder: () => void;
  onFocusField: (key: string | null) => void;
  onFieldAction: (actionId: string) => void;
  busyActionId: string | null;
  pending?: Set<string>;
  pathWarnings?: Map<string, { reason: string; suggestion?: string } | null>;
  onValidatePath?: (fieldKey: string, buildTool: 'maven' | 'gradle' | 'either', path: string) => void;
  fieldErrors?: Map<string, string>;
  workspaceFolderPath?: string;
  envFileStatus?: Map<string, EnvFileStatus>;
  onAddEnvFile?: () => void;
}

/**
 * The schema's sections as the IDE lays out a run configuration: the common fields on top, then
 * the type's fields and Advanced as collapsible groups, every field a label-column row. The groups
 * decide whether they start open when they mount (App remounts the form on every `init`).
 */
export function ConfigForm({ schema, values, onChange, onPickFolder, onFocusField, onFieldAction, busyActionId, pending, pathWarnings, onValidatePath, fieldErrors, workspaceFolderPath, envFileStatus, onAddEnvFile }: Props) {
  const preview = useMemo(() => {
    try { return buildCommandPreview(values as RunConfig, workspaceFolderPath); } catch { return ''; }
  }, [values, workspaceFolderPath]);

  const vals = values as Record<string, unknown>;
  const change = (next: Record<string, unknown>) => onChange(next as Partial<RunConfig>);
  const shared = {
    values: vals, onChange: change, onFocusField, onFieldAction,
    busyActionId, pending, pathWarnings, onValidatePath, fieldErrors,
    envFileStatus, onAddEnvFile,
  };

  // Two fields on one row (`inlineWith`): both labels (with their required marks and spinners) in
  // the label column, the small partner at its natural width beside the expanding one. When
  // either is hidden (`dependsOn`), the other is a normal row.
  const pairRow = (small: FormField, big: FormField, smallFirst: boolean, extra?: Record<string, unknown>) => {
    const smallCtl = <div key="s" className="rcm-pair-small"><FieldControl field={small} {...shared} {...(extra ?? {})} /></div>;
    const bigCtl = <div key="b" className="rcm-pair-big"><FieldControl field={big} {...shared} {...(extra ?? {})} /></div>;
    return (
      <div key={small.key + '+' + big.key} className="rcm-field" data-key={big.key}>
        <PairLabel fields={smallFirst ? [small, big] : [big, small]} pending={pending} />
        <div className="rcm-pair">{smallFirst ? [smallCtl, bigCtl] : [bigCtl, smallCtl]}</div>
      </div>
    );
  };

  const renderFields = (fields: FormField[], extraProps?: Record<string, unknown>) => {
    const out: ReactElement[] = [];
    const single = (f: FormField) => <Field key={f.key} field={f} {...shared} {...(extraProps ?? {})} />;
    for (let i = 0; i < fields.length; i++) {
      const cur = fields[i];
      const next = fields[i + 1];
      // Pair: cur has inlineWith:'next' (cur is the small one, partner expands).
      if (cur.inlineWith === 'next' && next) {
        if (isFieldVisible(cur, vals) && isFieldVisible(next, vals)) out.push(pairRow(cur, next, true, extraProps));
        else out.push(single(cur), single(next));
        i++; // consumed both
        continue;
      }
      // Pair: cur has inlineWith:'previous' (the previous field expands; we sit on the right).
      if (cur.inlineWith === 'previous' && i > 0 && isFieldVisible(fields[i - 1], vals) && isFieldVisible(cur, vals)) {
        out.pop();
        out.push(pairRow(cur, fields[i - 1], false, extraProps));
        continue;
      }
      out.push(single(cur));
    }
    return out;
  };

  // Every save attempt rejected on a field opens the group that holds it: App sets a new
  // `fieldErrors` map per attempt, which is the group's reveal signal.
  const revealOn = (fields: FormField[]) => (fields.some(f => fieldErrors?.has(f.key)) ? fieldErrors : undefined);

  return (
    <div className="rcm-form">
      <div className="rcm-fields">
        {renderFields(schema.common, { onPickFolder })}
      </div>
      {schema.typeSpecific.length > 0 && (
        <Collapsible title="Run configuration" defaultOpen revealOn={revealOn(schema.typeSpecific)}>
          <div className="rcm-fields">{renderFields(schema.typeSpecific)}</div>
        </Collapsible>
      )}
      {schema.advanced.length > 0 && (
        <Collapsible title="Advanced" defaultOpen={advancedHasValues(schema.advanced, vals)} revealOn={revealOn(schema.advanced)}>
          <div className="rcm-fields">{renderFields(schema.advanced)}</div>
        </Collapsible>
      )}
      {preview && (
        <div className="rcm-field rcm-preview-row">
          <div className="rcm-label"><span>Command line</span></div>
          <div className="rcm-preview" aria-label="Command line preview">{preview}</div>
        </div>
      )}
    </div>
  );
}
