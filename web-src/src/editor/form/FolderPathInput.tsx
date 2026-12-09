import { Glyph } from '../../tree/icons';
import { IconButton } from '../ui/IconButton';

interface Warning {
  reason: string;
  suggestion?: string;
}

interface Props {
  id?: string;
  ariaLabel?: string;
  ariaRequired?: true;
  value: string;
  onChange: (next: string) => void;
  onPick: () => void;
  onFocus?: () => void;
  onBlur?: () => void;
  // When the field is opted-in to build-path validation and a check has
  // come back with a problem, the result lives here. Rendered as a
  // warning line under the input plus (when `suggestion` is set) an
  // "Apply suggestion" button that replaces the value.
  warning?: Warning | null;
  onApplySuggestion?: (path: string) => void;
}

// A path field with the folder button inside its frame, like the IDE's TextFieldWithBrowseButton.
export function FolderPathInput({ id, ariaLabel, ariaRequired, value, onChange, onPick, onFocus, onBlur, warning, onApplySuggestion }: Props) {
  return (
    <>
      <div className="rcm-input-group">
        <input
          id={id}
          aria-label={ariaLabel}
          aria-required={ariaRequired}
          value={value}
          onChange={e => onChange(e.target.value)}
          placeholder="(workspace folder)"
          onFocus={onFocus}
          onBlur={onBlur}
        />
        <IconButton icon="folder" label="Browse…" tooltip="Browse for a folder" onClick={onPick} />
      </div>
      {warning && (
        <div className="rcm-message" data-tone="warning">
          <Glyph name="warning" />
          <span>{warning.reason}</span>
          {warning.suggestion !== undefined && onApplySuggestion && (
            <button
              type="button"
              className="rcm-link"
              onClick={() => onApplySuggestion(warning.suggestion!)}
            >
              Use {warning.suggestion || '(workspace root)'}
            </button>
          )}
        </div>
      )}
    </>
  );
}
